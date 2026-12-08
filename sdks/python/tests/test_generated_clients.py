import asyncio
import json
from datetime import datetime
from http import HTTPStatus
from pathlib import Path
from uuid import UUID

import httpx
import pytest
from attrs import NOTHING, fields

from tsix import sign_agent_request
from tsix._generated.agent_control import AuthenticatedClient, Client as AgentControlClient
from tsix._generated.agent_control.api.health import get_open_api
from tsix._generated.agent_control.api.identity import (
    get_agent_identity,
    register_agent,
    register_organization,
)
from tsix._generated.agent_control.models import RegisterAgent
from tsix._generated.payments import Client as PaymentsClient
from tsix._generated.payments import AuthenticatedClient as MerchantClient
from tsix._generated.payments.api.health import get_health, get_readiness
from tsix._generated.payments.api.payment_intents import create_payment_intent, get_payment_intent
from tsix._generated.payments.models import CreatePaymentIntent, PaymentIntent, PaymentIntentResponse
from tsix.payments import create_payment_intent as create_intent
from tsix.payments import create_payment_intent_async


def test_registry_and_signed_agent_lookup_use_separate_credentials() -> None:
    organization_path = "/v1/organizations/test-org"
    agent_path = f"{organization_path}/agents/test-agent"
    registration = {"wallet": "fixture-wallet", "request_key": "fixture-request-key"}
    proof = sign_agent_request("GET", agent_path, b"", lambda _: bytes(range(64)))
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append((request.method, request.url.path))
        if request.method == "PUT":
            assert request.headers["Authorization"] == "Bearer fixture-token"
            if request.url.path == agent_path:
                assert json.loads(request.content) == registration
                assert request.headers["Content-Type"] == "application/json"
            else:
                assert request.url.path == organization_path
                assert request.content == b""
            return httpx.Response(204)
        assert request.method == "GET"
        assert request.url.path == agent_path
        assert "Authorization" not in request.headers
        assert all(request.headers[name] == value for name, value in proof.items())
        return httpx.Response(
            200,
            json={
                "organization_id": "test-org",
                "agent_id": "test-agent",
                "wallet": registration["wallet"],
                "registration_grants_transfer": False,
            },
        )

    transport = {"transport": httpx.MockTransport(send)}
    with AuthenticatedClient(
        base_url="https://agents.example", token="fixture-token", httpx_args=transport
    ) as registry:
        organization = register_organization.sync_detailed("test-org", client=registry)
        agent = register_agent.sync_detailed(
            "test-org",
            "test-agent",
            client=registry,
            body=RegisterAgent(**registration),
        )
    assert organization.status_code == agent.status_code == HTTPStatus.NO_CONTENT
    with AgentControlClient(base_url="https://agents.example", httpx_args=transport) as agents:
        identity = get_agent_identity.sync(
            "test-org",
            "test-agent",
            client=agents,
            x_tsix_timestamp=proof["X-TSIX-Timestamp"],
            x_tsix_nonce=proof["X-TSIX-Nonce"],
            x_tsix_signature=proof["X-TSIX-Signature"],
        )
    assert identity and identity.agent_id == "test-agent"
    assert identity.registration_grants_transfer is False
    assert seen == [("PUT", organization_path), ("PUT", agent_path), ("GET", agent_path)]


def test_agent_control_contract_is_parsed_as_yaml_text() -> None:
    def send(request: httpx.Request) -> httpx.Response:
        assert request.method == "GET"
        assert request.url.path == "/openapi.yaml"
        return httpx.Response(
            200,
            text="openapi: 3.1.0\n",
            headers={"Content-Type": "application/yaml"},
        )

    with AgentControlClient(
        base_url="https://agents.example", httpx_args={"transport": httpx.MockTransport(send)}
    ) as client:
        assert get_open_api.sync(client=client) == "openapi: 3.1.0\n"


def test_payments_health_and_readiness_preserve_http_status() -> None:
    def send(request: httpx.Request) -> httpx.Response:
        assert request.method == "GET"
        if request.url.path == "/healthz":
            return httpx.Response(200, json={"status": "ok"})
        assert request.url.path == "/readyz"
        return httpx.Response(503, json={"status": "unavailable"})

    with PaymentsClient(
        base_url="https://payments.example", httpx_args={"transport": httpx.MockTransport(send)}
    ) as client:
        health = get_health.sync(client=client)
        readiness = get_readiness.sync_detailed(client=client)
    assert health and health.to_dict() == {"status": "ok"}
    assert readiness.status_code == HTTPStatus.SERVICE_UNAVAILABLE
    assert readiness.parsed and readiness.parsed.to_dict() == {"status": "unavailable"}


def test_payment_intent_model_matches_the_shared_record() -> None:
    root = Path(__file__).resolve().parents[3] / "contracts" / "events"
    shared = json.loads((root / "payment-intent.schema.json").read_text(encoding="utf-8"))
    record = shared["properties"]["data"]
    assert {field.name for field in fields(PaymentIntent)} == set(record["properties"])
    assert {field.name for field in fields(PaymentIntent) if field.default is NOTHING} == set(record["required"])
    example = json.loads((root / "examples" / "payment-intent.json").read_text(encoding="utf-8"))["data"]
    wire = PaymentIntent.from_dict(example).to_dict()
    assert datetime.fromisoformat(wire["expires_at"]) == datetime.fromisoformat(example["expires_at"])
    assert {**wire, "expires_at": example["expires_at"]} == example


def test_payment_intent_routes_send_bearer_auth_and_preserve_amount() -> None:
    payload = {
        "amount": "9007199254740993",
        "asset": "So11111111111111111111111111111111111111112",
        "network": "solana-devnet",
        "destination": "11111111111111111111111111111111",
        "expires_at": "2030-01-01T00:00:00Z",
    }

    def send(request: httpx.Request) -> httpx.Response:
        assert request.headers["Authorization"] == "Bearer fixture-merchant"
        if request.method == "POST":
            assert request.url.path == "/v1/payment_intents"
            assert request.headers["Idempotency-Key"] == "request-1"
            wire = json.loads(request.content)
            assert datetime.fromisoformat(wire["expires_at"]) == datetime.fromisoformat(payload["expires_at"])
            assert {**wire, "expires_at": payload["expires_at"]} == payload
        else:
            assert request.method == "GET"
            assert request.url.path == "/v1/payment_intents/pi_fixture"
        return httpx.Response(
            501, json={"code": "payment_intents_unavailable", "message": "Unavailable"}
        )

    with MerchantClient(
        base_url="https://payments.example",
        token="fixture-merchant",
        httpx_args={"transport": httpx.MockTransport(send)},
    ) as client:
        created = create_payment_intent.sync_detailed(
            client=client, body=CreatePaymentIntent.from_dict(payload), idempotency_key="request-1"
        )
        read = get_payment_intent.sync_detailed("pi_fixture", client=client)
    for result in (created, read):
        assert result.status_code == HTTPStatus.NOT_IMPLEMENTED
        assert result.parsed and result.parsed.code == "payment_intents_unavailable"


def test_payment_sdk_generates_keys_and_preserves_explicit_retries() -> None:
    seen: list[tuple[str, bytes]] = []
    body = CreatePaymentIntent.from_dict(
        {
            "amount": "42",
            "asset": "So11111111111111111111111111111111111111112",
            "network": "solana-devnet",
            "destination": "11111111111111111111111111111111",
            "expires_at": "2030-01-01T00:00:00Z",
        }
    )

    def send(request: httpx.Request) -> httpx.Response:
        seen.append((request.headers["Idempotency-Key"], request.content))
        return httpx.Response(
            501, json={"code": "payment_intents_unavailable", "message": "Unavailable"}
        )

    options = {
        "base_url": "https://payments.example",
        "token": "fixture-merchant",
        "httpx_args": {"transport": httpx.MockTransport(send)},
    }

    async def send_async() -> None:
        async with MerchantClient(**options) as client:
            await create_payment_intent_async(client=client, body=body)
            await create_payment_intent_async(client=client, body=body, idempotency_key=seen[0][0])

    with MerchantClient(**options) as client:
        create_intent(client=client, body=body)
    asyncio.run(send_async())
    assert UUID(seen[0][0]).version == UUID(seen[1][0]).version == 4
    assert seen[0][0] != seen[1][0]
    assert seen[2] == seen[0]


def test_payment_sdk_retries_with_identical_bytes_after_response_timeout() -> None:
    example = Path(__file__).resolve().parents[3] / "contracts/events/examples/payment-intent.json"
    intent = json.loads(example.read_text(encoding="utf-8"))["data"]
    key = intent["idempotency_key"]
    payload = {
        field: intent[field] for field in ("amount", "asset", "network", "destination", "expires_at")
    }
    body = CreatePaymentIntent.from_dict(payload)
    requests: list[bytes] = []

    def send(request: httpx.Request) -> httpx.Response:
        assert request.method == "POST"
        assert request.url.path == "/v1/payment_intents"
        assert request.headers["Authorization"] == "Bearer fixture-merchant"
        assert request.headers.get_list("Idempotency-Key") == [key]
        requests.append(request.content)
        if len(requests) == 1:
            raise httpx.ReadTimeout("create response was lost", request=request)
        return httpx.Response(201, json={"intent": intent, "status": "requires_payment"})

    with MerchantClient(
        base_url="https://payments.example",
        token="fixture-merchant",
        httpx_args={"transport": httpx.MockTransport(send)},
    ) as client, pytest.raises(httpx.ReadTimeout):
        create_intent(client=client, body=body, idempotency_key=key)

    async def retry() -> None:
        async with MerchantClient(
            base_url="https://payments.example",
            token="fixture-merchant",
            httpx_args={"transport": httpx.MockTransport(send)},
        ) as client:
            result = await create_payment_intent_async(client=client, body=body, idempotency_key=key)
        assert result.status_code == HTTPStatus.CREATED
        assert isinstance(result.parsed, PaymentIntentResponse)
        assert result.parsed.status == "requires_payment"
        assert result.parsed.intent.intent_id == intent["intent_id"]
        assert result.parsed.intent.amount == intent["amount"]
        assert result.parsed.intent.asset == intent["asset"]
        assert result.parsed.intent.idempotency_key == key

    asyncio.run(retry())
    first, second = requests
    assert first == second
    wire = json.loads(first)
    assert datetime.fromisoformat(wire["expires_at"]) == datetime.fromisoformat(payload["expires_at"])
    assert {**wire, "expires_at": payload["expires_at"]} == payload
