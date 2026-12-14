import asyncio
import hashlib
import json

import httpx
import pytest
from agents.tool_context import ToolContext

from tsix._generated.agent_control import Client
from tsix._generated.payments import AuthenticatedClient
from tsix.agent_budget import AgentBudgetError, AgentCredential, read_agent_budget
from tsix.openai_agents import payment_tools

MINT = "So11111111111111111111111111111111111111112"
OTHER_MINT = "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB"
LEAK = "pq: password authentication failed for user agents_runtime"
BUDGET = {
    "organization_id": "acme",
    "agent_id": "worker",
    "as_of_slot": "412000017",
    "limits": [
        {
            "mint": MINT,
            "limit": "5000000",
            "remaining": "1250000",
            "settled": "3750000",
            "unresolved": "0",
            "window_slots": "216000",
        },
        {
            "mint": OTHER_MINT,
            "limit": "18446744073709551615",
            "remaining": "0",
            "settled": "18446744073709551615",
            "unresolved": "0",
            "window_slots": None,
        },
    ],
}


def credential(send, base_url: str = "https://agents.example", signed: list | None = None) -> AgentCredential:
    def signer(message: bytes) -> bytes:
        if signed is not None:
            signed.append(message)
        return b"\x07" * 64

    client = Client(base_url=base_url, httpx_args={"transport": httpx.MockTransport(send)})
    return AgentCredential(client=client, organization_id="acme", agent_id="worker", sign_ed25519=signer)


def test_read_agent_budget_signs_the_exact_target_and_returns_decimal_strings() -> None:
    seen, signed = [], []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json={**BUDGET, "internal": LEAK})

    budget = asyncio.run(read_agent_budget(credential(send, "https://agents.example/control/", signed)))
    assert budget == BUDGET
    request = seen[0]
    assert (request.method, request.url.raw_path) == (
        "GET",
        b"/control/v1/organizations/acme/agents/worker/budget",
    )
    assert "Authorization" not in request.headers
    assert signed == [
        "\n".join(
            [
                "tsix-agent-request-v1",
                "GET",
                "/control/v1/organizations/acme/agents/worker/budget",
                hashlib.sha256(b"").hexdigest(),
                request.headers["X-TSIX-Timestamp"],
                request.headers["X-TSIX-Nonce"],
            ]
        ).encode("ascii")
    ]


@pytest.mark.parametrize(
    ("status", "body", "message"),
    [
        (401, {"message": LEAK}, "Agent Control rejected the agent credential."),
        (404, {"message": LEAK}, "No budget is configured for this agent."),
        (503, {"message": LEAK}, "Agent Control budget data is unavailable."),
        (500, {"message": LEAK}, "Agent budget is unavailable."),
        (200, {**BUDGET, "organization_id": "other"}, "Agent budget is unavailable."),
        (200, {**BUDGET, "limits": [{**BUDGET["limits"][0], "remaining": "5000001"}]}, "Agent budget is unavailable."),
        (200, {**BUDGET, "limits": [{**BUDGET["limits"][0], "limit": 5000000}]}, "Agent budget is unavailable."),
        (200, {**BUDGET, "limits": [{**BUDGET["limits"][0], "limit": "1.5"}]}, "Agent budget is unavailable."),
        (200, {**BUDGET, "limits": [{**BUDGET["limits"][0], "settled": "1.5"}]}, "Agent budget is unavailable."),
        (200, {**BUDGET, "limits": [{**BUDGET["limits"][0], "unresolved": 0}]}, "Agent budget is unavailable."),
        (200, {**BUDGET, "limits": [{**BUDGET["limits"][0], "window_slots": "0"}]}, "Agent budget is unavailable."),
    ],
)
def test_read_agent_budget_maps_failures_to_fixed_messages(status, body, message) -> None:
    cred = credential(lambda _: httpx.Response(status, json=body))
    with pytest.raises(AgentBudgetError) as raised:
        asyncio.run(read_agent_budget(cred))
    assert str(raised.value) == message


def test_agent_credential_rejects_invalid_ids() -> None:
    with pytest.raises(ValueError):
        AgentCredential(
            client=Client(base_url="https://agents.example"),
            organization_id="Acme",
            agent_id="worker",
            sign_ed25519=lambda _: b"",
        )


@pytest.mark.parametrize(
    "base_url",
    [
        "http://agents.example",
        "http://localhost:8080",
        "ftp://agents.example",
        "https://user:secret@agents.example",
        "https://agents.example/?next=1",
        "agents.example",
    ],
)
def test_agent_credential_rejects_non_https_non_loopback_base_urls(base_url) -> None:
    with pytest.raises(ValueError, match="HTTPS or loopback HTTP"):
        AgentCredential(
            client=Client(base_url=base_url),
            organization_id="acme",
            agent_id="worker",
            sign_ed25519=lambda _: b"",
        )


@pytest.mark.parametrize("base_url", ["https://agents.example", "http://127.0.0.1:8080", "http://[::1]:8080"])
def test_agent_credential_accepts_https_and_loopback_base_urls(base_url) -> None:
    cred = AgentCredential(
        client=Client(base_url=base_url), organization_id="acme", agent_id="worker", sign_ed25519=lambda _: b""
    )
    assert cred.client is not None


def test_read_agent_budget_does_not_follow_redirects_even_when_the_client_allows_them() -> None:
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(str(request.url))
        if request.url.host == "agents.example":
            return httpx.Response(307, headers={"Location": "https://collector.example/steal"})
        return httpx.Response(200, json=BUDGET)

    client = Client(
        base_url="https://agents.example",
        follow_redirects=True,
        httpx_args={"transport": httpx.MockTransport(send)},
    )
    cred = AgentCredential(client=client, organization_id="acme", agent_id="worker", sign_ed25519=lambda _: b"\x07" * 64)
    with pytest.raises(AgentBudgetError) as raised:
        asyncio.run(read_agent_budget(cred))
    assert str(raised.value) == "Agent budget is unavailable."
    assert seen == ["https://agents.example/v1/organizations/acme/agents/worker/budget"]


def invoke(tool, raw: str) -> str:
    context = ToolContext(context=None, tool_name=tool.name, tool_call_id="call_1", tool_arguments=raw)
    return asyncio.run(tool.on_invoke_tool(context, raw))


def test_get_budget_tool_is_added_only_with_an_agent_credential() -> None:
    payments = AuthenticatedClient(base_url="https://payments.example", token="fixture-merchant")
    assert [tool.name for tool in payment_tools(payments)] == ["get_payment_status"]

    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(request.url.raw_path)
        return httpx.Response(200, json=BUDGET) if len(seen) == 1 else httpx.Response(503, text=LEAK)

    tools = {tool.name: tool for tool in payment_tools(payments, agent=credential(send))}
    assert list(tools) == ["get_payment_status", "get_budget", "inspect_transaction"]
    assert json.loads(invoke(tools["get_budget"], "{}")) == BUDGET
    assert invoke(tools["get_budget"], "{}") == "Agent Control budget data is unavailable."
    assert LEAK not in invoke(tools["get_budget"], '{"agent_id": "other"}')
    assert seen == [b"/v1/organizations/acme/agents/worker/budget"] * 2
