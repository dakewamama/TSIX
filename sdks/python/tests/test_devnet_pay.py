import asyncio
import base64
import hashlib
import hmac
import json
import time
from http import HTTPStatus
from pathlib import Path

import httpx
from agents import FunctionTool
from agents.tool_context import ToolContext

from tsix import Money, verify_webhook
from tsix._generated.agent_control import Client as AgentControlClient
from tsix._generated.payments import AuthenticatedClient as PaymentsClient
from tsix._generated.payments.api.payment_intents import get_payment_intent
from tsix._generated.payments.models import CreatePaymentIntent, PaymentIntentResponse
from tsix.agent_budget import AgentCredential, read_agent_budget
from tsix.agent_inspection import inspect_agent_transaction
from tsix.openai_agents import PaymentRequestPolicy, payment_tools
from tsix.payments import create_payment_intent_async

SETTLEMENT = json.loads(
    (Path(__file__).resolve().parents[3] / "deploy" / "devnet" / "settlement.json").read_text(encoding="utf-8")
)
DEVNET_SETTLEMENT_PROGRAM = "9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1"
DEVNET_USDC_MINT = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU"
DEVNET_TREASURY = SETTLEMENT["treasury"]
PAYER = "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU"
SOURCE_TOKEN_ACCOUNT = "9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM"
WIRE_TRANSACTION = "ZGV2bmV0IHNldHRsZW1lbnQgd2lyZSB0cmFuc2FjdGlvbg=="
ORGANIZATION_ID = "devnet-org"
AGENT_ID = "treasury-agent"
MERCHANT_TOKEN = "devnet-payments-merchant-token"
WEBHOOK_KEY = bytes([42] * 32)
WEBHOOK_SECRET = "whsec_" + base64.b64encode(WEBHOOK_KEY).decode("ascii")
PAYMENT_AMOUNT = "1250000"
INITIAL_LIMIT = "5000000"


def _deterministic_ed25519_signer(message: bytes) -> bytes:
    digest = hashlib.sha512(message).digest()
    return digest[:64]


def _sign_webhook_delivery(event_id: str, payload: dict) -> tuple[bytes, dict[str, str]]:
    raw_body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
    timestamp = str(time.time_ns() // 1_000_000_000)
    signed = f"{event_id}.{timestamp}.".encode("ascii") + raw_body
    sig = base64.b64encode(hmac.digest(WEBHOOK_KEY, signed, "sha256")).decode("ascii")
    headers = {
        "Content-Type": "application/json",
        "Webhook-Id": event_id,
        "Webhook-Timestamp": timestamp,
        "Webhook-Signature": f"v1,{sig}",
    }
    return raw_body, headers


class DevnetContractServer:
    """In-process mock implementing the devnet Payments Core + Agent Control HTTP contract."""

    def __init__(self) -> None:
        self.slot = 350_000_100
        self.limit = int(INITIAL_LIMIT)
        self.settled = 0
        self.intents: dict[str, dict] = {}
        self.by_idempotency_key: dict[str, dict] = {}
        self.requests: list[httpx.Request] = []

    def handle(self, request: httpx.Request) -> httpx.Response:
        self.requests.append(request)
        path = request.url.path
        budget_path = f"/v1/organizations/{ORGANIZATION_ID}/agents/{AGENT_ID}/budget"
        inspect_path = f"/v1/organizations/{ORGANIZATION_ID}/agents/{AGENT_ID}/inspections"

        if request.method == "GET" and path == budget_path:
            if not (
                request.headers.get("X-TSIX-Signature")
                and request.headers.get("X-TSIX-Timestamp")
                and request.headers.get("X-TSIX-Nonce")
            ):
                return httpx.Response(401, json={"code": "unauthorized", "message": "missing agent signature"})
            return httpx.Response(
                200,
                json={
                    "organization_id": ORGANIZATION_ID,
                    "agent_id": AGENT_ID,
                    "as_of_slot": str(self.slot),
                    "limits": [
                        {
                            "mint": DEVNET_USDC_MINT,
                            "limit": str(self.limit),
                            "remaining": str(self.limit - self.settled),
                            "settled": str(self.settled),
                            "unresolved": "0",
                            "window_slots": "9000",
                        }
                    ],
                },
            )

        if request.method == "POST" and path == inspect_path:
            if not (
                request.headers.get("X-TSIX-Signature")
                and request.headers.get("X-TSIX-Timestamp")
                and request.headers.get("X-TSIX-Nonce")
            ):
                return httpx.Response(401, json={"code": "unauthorized", "message": "missing agent signature"})
            self.slot += 1
            body = json.loads(request.content)
            declared = body.get("intent", {})
            amount_str = declared.get("amount", "")
            within_limit = (
                declared.get("mint") == DEVNET_USDC_MINT
                and declared.get("decimals") == 6
                and isinstance(amount_str, str)
                and amount_str.isdigit()
                and 0 < int(amount_str) <= self.limit - self.settled
            )
            return httpx.Response(
                200,
                json={
                    "organization_id": ORGANIZATION_ID,
                    "agent_id": AGENT_ID,
                    "verdict": "allow" if within_limit else "deny",
                    "reasons": [] if within_limit else [{"code": "budget_exceeded"}],
                    "as_of_slot": str(self.slot),
                },
            )

        if request.method == "POST" and path == "/v1/payment_intents":
            if request.headers.get("Authorization") != f"Bearer {MERCHANT_TOKEN}":
                return httpx.Response(401, json={"code": "unauthorized", "message": "invalid merchant token"})
            key = request.headers.get("Idempotency-Key")
            if not key:
                return httpx.Response(400, json={"code": "missing_idempotency_key", "message": "key required"})
            body = json.loads(request.content)
            existing = self.by_idempotency_key.get(key)
            if existing is not None:
                same = (
                    existing["intent"]["amount"] == body["amount"]
                    and existing["intent"]["asset"] == body["asset"]
                    and existing["intent"]["destination"] == body["destination"]
                    and existing["intent"]["network"] == body["network"]
                )
                if not same:
                    return httpx.Response(422, json={"code": "idempotency_conflict", "message": "conflict"})
                return httpx.Response(201, json=existing)
            if (
                body.get("network") != "solana-devnet"
                or body.get("asset") != DEVNET_USDC_MINT
                or not isinstance(body.get("amount"), str)
                or not body["amount"].isdigit()
                or int(body["amount"]) <= 0
            ):
                return httpx.Response(400, json={"code": "invalid_request", "message": "invalid devnet intent"})
            intent_id = f"pi_devnet_{len(self.intents) + 1}"
            record = {
                "intent": {
                    "intent_id": intent_id,
                    "revision": 1,
                    "organization_id": ORGANIZATION_ID,
                    "amount": body["amount"],
                    "asset": body["asset"],
                    "network": body["network"],
                    "destination": body["destination"],
                    "expires_at": body.get("expires_at", "2030-01-01T00:00:00Z"),
                    "idempotency_key": key,
                    "payment_mode": "immediate",
                },
                "status": "requires_payment",
            }
            self.intents[intent_id] = record
            self.by_idempotency_key[key] = record
            return httpx.Response(201, json=record)

        if request.method == "GET" and path.startswith("/v1/payment_intents/"):
            if request.headers.get("Authorization") != f"Bearer {MERCHANT_TOKEN}":
                return httpx.Response(401, json={"code": "unauthorized", "message": "invalid merchant token"})
            intent_id = path.removeprefix("/v1/payment_intents/")
            record = self.intents.get(intent_id)
            if record is None:
                return httpx.Response(404, json={"code": "not_found", "message": "intent not found"})
            return httpx.Response(200, json=record)

        return httpx.Response(404, json={"code": "not_found", "message": "route not found"})

    def confirm_settlement(self, intent_id: str) -> tuple[bytes, dict[str, str]]:
        record = self.intents[intent_id]
        self.slot += 2
        self.settled += int(record["intent"]["amount"])
        record["intent"]["revision"] += 1
        record["status"] = "succeeded"
        event = {
            "id": f"evt_{intent_id}_settled",
            "type": "payment_intent.succeeded",
            "cluster": "devnet",
            "program_id": DEVNET_SETTLEMENT_PROGRAM,
            "slot": str(self.slot),
            "signature": SETTLEMENT["deploySignature"],
            "data": {
                "intent_id": intent_id,
                "status": "succeeded",
                "amount": record["intent"]["amount"],
                "asset": record["intent"]["asset"],
                "destination": record["intent"]["destination"],
                "network": record["intent"]["network"],
            },
        }
        return _sign_webhook_delivery(event["id"], event)


def _invoke_tool(tool: FunctionTool, arguments: dict) -> str:
    raw = json.dumps(arguments)
    ctx = ToolContext(context=None, tool_name=tool.name, tool_call_id="call_devnet", tool_arguments=raw)
    return asyncio.run(tool.on_invoke_tool(ctx, raw))


def test_devnet_manifest_matches_expected_settlement_program_id() -> None:
    assert SETTLEMENT["cluster"] == "devnet"
    assert SETTLEMENT["programId"] == DEVNET_SETTLEMENT_PROGRAM


def test_python_sdk_devnet_end_to_end_payment_flow() -> None:
    server = DevnetContractServer()
    transport = {"transport": httpx.MockTransport(server.handle)}
    payment = Money(PAYMENT_AMOUNT, DEVNET_USDC_MINT)
    idempotency_key = "devnet-python-sdk-payment-0001"

    async def run_flow() -> None:
        agent_client = AgentControlClient(base_url="https://agents.devnet.tsix.local", httpx_args=transport)
        credential = AgentCredential(
            client=agent_client,
            organization_id=ORGANIZATION_ID,
            agent_id=AGENT_ID,
            sign_ed25519=_deterministic_ed25519_signer,
        )

        budget = await read_agent_budget(credential)
        assert budget["limits"][0]["mint"] == DEVNET_USDC_MINT
        assert budget["limits"][0]["remaining"] == INITIAL_LIMIT

        inspection = await inspect_agent_transaction(
            credential,
            WIRE_TRANSACTION,
            {
                "payer": PAYER,
                "source_token_account": SOURCE_TOKEN_ACCOUNT,
                "destination_token_account": DEVNET_TREASURY,
                "mint": payment.mint,
                "amount": payment.amount,
                "decimals": 6,
            },
        )
        assert inspection["verdict"] == "allow"
        assert inspection["reasons"] == []

        body = CreatePaymentIntent.from_dict(
            {
                "amount": str(payment.amount),
                "asset": payment.mint,
                "network": "solana-devnet",
                "destination": DEVNET_TREASURY,
                "expires_at": "2030-01-01T00:00:00Z",
            }
        )
        async with PaymentsClient(
            base_url="https://payments.devnet.tsix.local",
            token=MERCHANT_TOKEN,
            httpx_args=transport,
        ) as payments_client:
            created = await create_payment_intent_async(
                client=payments_client,
                body=body,
                idempotency_key=idempotency_key,
            )
            assert created.status_code == HTTPStatus.CREATED
            assert isinstance(created.parsed, PaymentIntentResponse)
            assert created.parsed.status.value == "requires_payment"
            assert created.parsed.intent.amount == PAYMENT_AMOUNT
            assert created.parsed.intent.asset == DEVNET_USDC_MINT
            assert created.parsed.intent.idempotency_key == idempotency_key

            retried = await create_payment_intent_async(
                client=payments_client,
                body=body,
                idempotency_key=idempotency_key,
            )
            assert isinstance(retried.parsed, PaymentIntentResponse)
            assert retried.parsed.intent.intent_id == created.parsed.intent.intent_id

            raw_webhook, webhook_headers = server.confirm_settlement(created.parsed.intent.intent_id)

            settled = await get_payment_intent.asyncio_detailed(
                created.parsed.intent.intent_id,
                client=payments_client,
            )
            assert settled.status_code == HTTPStatus.OK
            assert isinstance(settled.parsed, PaymentIntentResponse)
            assert settled.parsed.status.value == "succeeded"

        updated_budget = await read_agent_budget(credential)
        assert updated_budget["limits"][0]["settled"] == PAYMENT_AMOUNT
        assert updated_budget["limits"][0]["remaining"] == str(int(INITIAL_LIMIT) - payment.amount)

        assert verify_webhook(raw_webhook, webhook_headers, WEBHOOK_SECRET) is True
        assert verify_webhook(raw_webhook[1:], webhook_headers, WEBHOOK_SECRET) is False

    asyncio.run(run_flow())


def test_openai_agents_adapter_devnet_end_to_end_payment_flow() -> None:
    server = DevnetContractServer()
    transport = {"transport": httpx.MockTransport(server.handle)}
    agent_client = AgentControlClient(base_url="https://agents.devnet.tsix.local", httpx_args=transport)
    credential = AgentCredential(
        client=agent_client,
        organization_id=ORGANIZATION_ID,
        agent_id=AGENT_ID,
        sign_ed25519=_deterministic_ed25519_signer,
    )
    payments_client = PaymentsClient(
        base_url="https://payments.devnet.tsix.local",
        token=MERCHANT_TOKEN,
        httpx_args=transport,
    )
    policy = PaymentRequestPolicy(
        destination=DEVNET_TREASURY,
        max_amounts={DEVNET_USDC_MINT: INITIAL_LIMIT},
    )
    tools = {
        tool.name: tool
        for tool in payment_tools(payments_client, payment_requests=policy, agent=credential)
    }

    budget = json.loads(_invoke_tool(tools["get_budget"], {}))
    assert budget["limits"][0]["mint"] == DEVNET_USDC_MINT
    assert budget["limits"][0]["remaining"] == INITIAL_LIMIT

    inspection = json.loads(
        _invoke_tool(
            tools["inspect_transaction"],
            {
                "transaction": WIRE_TRANSACTION,
                "payer": PAYER,
                "source_token_account": SOURCE_TOKEN_ACCOUNT,
                "destination_token_account": DEVNET_TREASURY,
                "mint": DEVNET_USDC_MINT,
                "amount": PAYMENT_AMOUNT,
                "decimals": 6,
            },
        )
    )
    assert inspection["verdict"] == "allow"
    assert inspection["reasons"] == []

    idempotency_key = "devnet-openai-agents-payment-0001"
    created = json.loads(
        _invoke_tool(
            tools["create_payment_request"],
            {
                "amount": PAYMENT_AMOUNT,
                "mint": DEVNET_USDC_MINT,
                "idempotency_key": idempotency_key,
                "purpose": "Devnet settlement verification",
            },
        )
    )
    assert created["status"] == "requires_payment"
    assert created["amount"] == PAYMENT_AMOUNT
    assert created["mint"] == DEVNET_USDC_MINT
    assert created["network"] == "solana-devnet"
    assert created["destination"] == DEVNET_TREASURY

    raw_webhook, webhook_headers = server.confirm_settlement(created["intent_id"])

    status = json.loads(_invoke_tool(tools["get_payment_status"], {"intent_id": created["intent_id"]}))
    assert status == {"intent_id": created["intent_id"], "status": "succeeded"}

    assert verify_webhook(raw_webhook, webhook_headers, WEBHOOK_SECRET) is True
    assert any(
        req.method == "POST"
        and req.url.path == "/v1/payment_intents"
        and req.headers.get("Idempotency-Key") == idempotency_key
        for req in server.requests
    )
