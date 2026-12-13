import asyncio
import base64
import hashlib
import json

import httpx
import pytest
from agents.tool_context import ToolContext

from tsix._generated.agent_control import Client
from tsix._generated.payments import AuthenticatedClient
from tsix.agent_budget import AgentCredential
from tsix.agent_inspection import AgentInspectionError, inspect_agent_transaction
from tsix.openai_agents import payment_tools

LEAK = "pq: password authentication failed for user agents_runtime"
PATH = "/v1/organizations/acme/agents/worker/inspections"
TRANSACTION = base64.b64encode(b"fixture wire transaction bytes").decode("ascii")
INTENT = {
    "payer": "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
    "source_token_account": "9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM",
    "destination_token_account": "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB",
    "mint": "So11111111111111111111111111111111111111112",
    "amount": "250000",
    "decimals": 9,
}
ALLOWED = {"organization_id": "acme", "agent_id": "worker", "verdict": "allow", "reasons": [], "as_of_slot": "412000017"}
DENIED = {
    "organization_id": "acme",
    "agent_id": "worker",
    "verdict": "deny",
    "reasons": [
        {"code": "unknown_inner_program", "instruction": 1, "program": "MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr"}
    ],
    "as_of_slot": "412000018",
}


def credential(send, base_url: str = "https://agents.example", signed: list | None = None) -> AgentCredential:
    def signer(message: bytes) -> bytes:
        if signed is not None:
            signed.append(message)
        return b"\x07" * 64

    client = Client(base_url=base_url, httpx_args={"transport": httpx.MockTransport(send)})
    return AgentCredential(client=client, organization_id="acme", agent_id="worker", sign_ed25519=signer)


def test_inspect_agent_transaction_signs_the_declared_payment_and_returns_an_allow_verdict() -> None:
    seen, signed = [], []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json={**ALLOWED, "internal": LEAK})

    cred = credential(send, "https://agents.example/control/", signed)
    assert asyncio.run(inspect_agent_transaction(cred, TRANSACTION, INTENT)) == ALLOWED
    request = seen[0]
    assert (request.method, request.url.raw_path) == ("POST", b"/control" + PATH.encode("ascii"))
    assert "Authorization" not in request.headers
    assert request.headers["Content-Type"] == "application/json"
    assert json.loads(request.content) == {
        "transaction": "Zml4dHVyZSB3aXJlIHRyYW5zYWN0aW9uIGJ5dGVz",
        "intent": {
            "payer": "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
            "source_token_account": "9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM",
            "destination_token_account": "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB",
            "mint": "So11111111111111111111111111111111111111112",
            "amount": "250000",
            "decimals": 9,
        },
    }
    assert signed == [
        "\n".join(
            [
                "tsix-agent-request-v1",
                "POST",
                "/control" + PATH,
                hashlib.sha256(request.content).hexdigest(),
                request.headers["X-TSIX-Timestamp"],
                request.headers["X-TSIX-Nonce"],
            ]
        ).encode("ascii")
    ]


def test_inspect_agent_transaction_returns_a_deny_verdict_with_its_code_instruction_and_program() -> None:
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(json.loads(request.content))
        return httpx.Response(200, json=DENIED)

    verdict = asyncio.run(inspect_agent_transaction(credential(send), TRANSACTION, {**INTENT, "amount": 250000}))
    assert verdict == {
        "organization_id": "acme",
        "agent_id": "worker",
        "verdict": "deny",
        "reasons": [
            {"code": "unknown_inner_program", "instruction": 1, "program": "MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr"}
        ],
        "as_of_slot": "412000018",
    }
    assert seen[0]["intent"]["amount"] == "250000"


@pytest.mark.parametrize(
    ("status", "body", "message"),
    [
        (400, {"message": LEAK}, "Agent Control rejected the transaction or the declared payment as malformed."),
        (401, {"message": LEAK}, "Agent Control rejected the agent credential."),
        (404, {"message": LEAK}, "No policy is configured for this agent."),
        (503, {"message": LEAK}, "Agent Control policy data is unavailable."),
        (500, {"message": LEAK}, "Transaction inspection is unavailable."),
        (200, {**ALLOWED, "agent_id": "other"}, "Transaction inspection is unavailable."),
        (200, {**ALLOWED, "verdict": "needs_approval"}, "Transaction inspection is unavailable."),
        (200, {**ALLOWED, "reasons": DENIED["reasons"]}, "Transaction inspection is unavailable."),
        (200, {**DENIED, "reasons": []}, "Transaction inspection is unavailable."),
        (200, {**DENIED, "reasons": [{"code": "Unknown Program"}]}, "Transaction inspection is unavailable."),
        (200, {**DENIED, "reasons": [{"code": "unknown_program", "instruction": "1"}]}, "Transaction inspection is unavailable."),
        (200, {**DENIED, "reasons": [{"code": "unknown_program", "instruction": 1.0}]}, "Transaction inspection is unavailable."),
        (200, {**DENIED, "reasons": [{"code": "unknown_program", "instruction": -1}]}, "Transaction inspection is unavailable."),
        (200, {**DENIED, "reasons": [{"code": "unknown_program", "program": "not-a-program"}]}, "Transaction inspection is unavailable."),
        (200, {**ALLOWED, "as_of_slot": 412000017}, "Transaction inspection is unavailable."),
        (200, {**ALLOWED, "as_of_slot": "18446744073709551616"}, "Transaction inspection is unavailable."),
    ],
)
def test_inspect_agent_transaction_maps_failures_to_fixed_messages(status, body, message) -> None:
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(status, json=body)

    with pytest.raises(AgentInspectionError) as raised:
        asyncio.run(inspect_agent_transaction(credential(send), TRANSACTION, INTENT))
    assert str(raised.value) == message
    assert len(seen) == 1


@pytest.mark.parametrize(
    ("transaction", "intent", "error"),
    [
        (TRANSACTION, {**INTENT, "amount": 1.5}, TypeError),
        (TRANSACTION, {**INTENT, "amount": 250000.0}, TypeError),
        (TRANSACTION, {**INTENT, "amount": "1.5"}, TypeError),
        (TRANSACTION, {**INTENT, "amount": True}, TypeError),
        (TRANSACTION, {**INTENT, "amount": -1}, ValueError),
        (TRANSACTION, {**INTENT, "amount": "18446744073709551616"}, ValueError),
        (TRANSACTION, {**INTENT, "mint": "USDC"}, ValueError),
        (TRANSACTION, {**INTENT, "decimals": 6.0}, ValueError),
        (TRANSACTION, {**INTENT, "decimals": 256}, ValueError),
        (TRANSACTION, {**INTENT, "memo": "x"}, ValueError),
        (TRANSACTION, {k: v for k, v in INTENT.items() if k != "payer"}, ValueError),
        ("not base64!", INTENT, ValueError),
        ("A" * 1648, INTENT, ValueError),
    ],
)
def test_inspect_agent_transaction_rejects_floats_and_malformed_intents_before_any_request(
    transaction, intent, error
) -> None:
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json=ALLOWED)

    with pytest.raises(error):
        asyncio.run(inspect_agent_transaction(credential(send), transaction, intent))
    assert seen == []


def invoke(tool, raw: str) -> str:
    context = ToolContext(context=None, tool_name=tool.name, tool_call_id="call_1", tool_arguments=raw)
    return asyncio.run(tool.on_invoke_tool(context, raw))


def tool_arguments(**overrides) -> str:
    return json.dumps({"transaction": TRANSACTION, **INTENT, "amount": "250", **overrides})


def test_inspect_transaction_tool_is_added_only_with_an_agent_credential_and_returns_the_verdict() -> None:
    payments = AuthenticatedClient(base_url="https://payments.example", token="fixture-merchant")
    assert "inspect_transaction" not in [tool.name for tool in payment_tools(payments)]

    seen = []
    replies = [
        httpx.Response(200, json={**ALLOWED, "note": LEAK}),
        httpx.Response(200, json={**DENIED, "reasons": [{"code": "amount_mismatch", "instruction": 2}]}),
        httpx.Response(503, text=LEAK),
    ]

    def send(request: httpx.Request) -> httpx.Response:
        seen.append((request.method, request.url.raw_path, "X-TSIX-Signature" in request.headers, json.loads(request.content)))
        return replies[len(seen) - 1]

    tools = {tool.name: tool for tool in payment_tools(payments, agent=credential(send))}
    assert list(tools) == ["get_payment_status", "get_budget", "inspect_transaction"]
    assert json.loads(invoke(tools["inspect_transaction"], tool_arguments())) == ALLOWED
    assert json.loads(invoke(tools["inspect_transaction"], tool_arguments(amount="251"))) == {
        **DENIED,
        "reasons": [{"code": "amount_mismatch", "instruction": 2}],
    }
    assert invoke(tools["inspect_transaction"], tool_arguments()) == "Agent Control policy data is unavailable."
    intent = {**INTENT, "amount": "250"}
    assert seen == [
        ("POST", PATH.encode("ascii"), True, {"transaction": TRANSACTION, "intent": intent}),
        ("POST", PATH.encode("ascii"), True, {"transaction": TRANSACTION, "intent": {**intent, "amount": "251"}}),
        ("POST", PATH.encode("ascii"), True, {"transaction": TRANSACTION, "intent": intent}),
    ]


@pytest.mark.parametrize(
    "raw",
    [
        tool_arguments(amount=250),
        tool_arguments(amount="2.5"),
        tool_arguments(amount="0"),
        tool_arguments(mint="USDC"),
        tool_arguments(decimals=6.5),
        tool_arguments(transaction="not base64!"),
        tool_arguments(agent_id="other"),
    ],
)
def test_inspect_transaction_tool_refuses_floats_and_malformed_arguments_before_any_request(raw) -> None:
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json=ALLOWED)

    payments = AuthenticatedClient(base_url="https://payments.example", token="fixture-merchant")
    tools = {tool.name: tool for tool in payment_tools(payments, agent=credential(send))}
    result = invoke(tools["inspect_transaction"], raw)
    assert result != json.dumps(ALLOWED)
    assert LEAK not in result
    assert seen == []
