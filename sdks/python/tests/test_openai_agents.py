import asyncio
import json
from datetime import UTC, datetime, timedelta

import httpx
import pytest
from agents import FunctionTool
from agents.tool_context import ToolContext

from tsix._generated.payments import AuthenticatedClient
from tsix.openai_agents import PaymentRequestPolicy, payment_tools

MINT = "So11111111111111111111111111111111111111112"
OTHER_MINT = "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB"
DESTINATION = "11111111111111111111111111111111"
KEY = "3f0c2b9e-5d61-4a7e-9a52-6d1c0e4b7a10"
LEAK = "pq: password authentication failed for user payments_runtime"
GENERIC = "An error occurred while running the tool."


def invoke(tool: FunctionTool, arguments: dict | str) -> str:
    raw = arguments if isinstance(arguments, str) else json.dumps(arguments)
    context = ToolContext(context=None, tool_name=tool.name, tool_call_id="call_1", tool_arguments=raw)
    return asyncio.run(tool.on_invoke_tool(context, raw))


def tools_for(send, policy: PaymentRequestPolicy | None = None) -> dict[str, FunctionTool]:
    client = AuthenticatedClient(
        base_url="https://payments.example",
        token="fixture-merchant",
        httpx_args={"transport": httpx.MockTransport(send)},
    )
    return {tool.name: tool for tool in payment_tools(client, payment_requests=policy)}


def policy() -> PaymentRequestPolicy:
    return PaymentRequestPolicy(destination=DESTINATION, max_amounts={MINT: "1000000"})


def intent(intent_id: str, **overrides: str) -> dict:
    record = {
        "intent_id": intent_id,
        "revision": 1,
        "organization_id": "org_fixture",
        "amount": "250000",
        "asset": MINT,
        "network": "solana-devnet",
        "destination": DESTINATION,
        "expires_at": "2030-01-01T00:00:00Z",
        "idempotency_key": KEY,
        "payment_mode": "immediate",
    }
    return {**record, **overrides}


def test_without_a_policy_only_the_read_tool_is_exposed() -> None:
    assert list(tools_for(lambda _: httpx.Response(500))) == ["get_payment_status"]


def test_get_payment_status_reads_the_intent_with_the_merchant_key() -> None:
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json={"intent": intent("pi_fixture"), "status": "succeeded"})

    output = invoke(tools_for(send)["get_payment_status"], {"intent_id": "pi_fixture"})
    assert json.loads(output) == {"intent_id": "pi_fixture", "status": "succeeded"}
    assert [(r.method, r.url.raw_path) for r in seen] == [("GET", b"/v1/payment_intents/pi_fixture")]
    assert seen[0].headers["Authorization"] == "Bearer fixture-merchant"
    assert "Idempotency-Key" not in seen[0].headers


@pytest.mark.parametrize(
    "arguments",
    [
        {"intent_id": "../admin"},
        {"intent_id": "pi/fixture"},
        {"intent_id": "pi_fixture\n"},
        {"intent_id": ""},
        {"intent_id": "p" * 129},
        {"intent_id": 7},
        {"intent_id": "pi_fixture", "organization_id": "org_other"},
        {},
        "not json",
    ],
)
def test_get_payment_status_rejects_invalid_arguments_before_sending(arguments) -> None:
    seen = []
    tool = tools_for(lambda request: seen.append(request) or httpx.Response(500))["get_payment_status"]
    assert invoke(tool, arguments) == GENERIC
    assert seen == []


@pytest.mark.parametrize(
    ("response", "expected"),
    [
        (httpx.Response(401, json={"code": "unauthorized", "message": LEAK}), "Payments rejected the configured credential."),
        (httpx.Response(403, json={"code": "forbidden", "message": LEAK}), "The configured credential cannot read this payment."),
        (httpx.Response(404, json={"code": "not_found", "message": LEAK}), "Payment intent was not found."),
        (httpx.Response(501, json={"code": "unavailable", "message": LEAK}), "This Payments deployment does not provide intent status."),
        (httpx.Response(500, text=LEAK), "Payment status is unavailable."),
        (httpx.Response(200, json={"intent": {"intent_id": "pi_fixture"}, "detail": LEAK}), "Payment status is unavailable."),
        (httpx.Response(200, json={"intent": intent("pi_other"), "status": "succeeded"}), "Payment status is unavailable."),
    ],
)
def test_get_payment_status_does_not_pass_upstream_details_to_the_model(response, expected) -> None:
    output = invoke(tools_for(lambda _: response)["get_payment_status"], {"intent_id": "pi_fixture"})
    assert output == expected
    assert LEAK not in output


def test_get_payment_status_hides_transport_errors() -> None:
    def send(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError(LEAK, request=request)

    assert invoke(tools_for(send)["get_payment_status"], {"intent_id": "pi_fixture"}) == "Payment status is unavailable."


def test_create_payment_request_uses_the_fixed_destination_and_explicit_key() -> None:
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(201, json={"intent": intent("pi_new"), "status": "requires_payment"})

    before = datetime.now(UTC)
    output = invoke(
        tools_for(send, policy())["create_payment_request"],
        {"amount": "250000", "mint": MINT, "idempotency_key": KEY, "purpose": "Invoice 42"},
    )
    assert json.loads(output) == {
        "intent_id": "pi_new",
        "status": "requires_payment",
        "amount": "250000",
        "mint": MINT,
        "network": "solana-devnet",
        "destination": DESTINATION,
        "expires_at": "2030-01-01T00:00:00+00:00",
    }
    [request] = seen
    assert (request.method, request.url.raw_path) == ("POST", b"/v1/payment_intents")
    assert request.headers["Authorization"] == "Bearer fixture-merchant"
    assert request.headers["Idempotency-Key"] == KEY
    body = json.loads(request.content)
    expires_at = datetime.fromisoformat(body.pop("expires_at"))
    assert body == {
        "amount": "250000",
        "asset": MINT,
        "network": "solana-devnet",
        "destination": DESTINATION,
        "purpose": "Invoice 42",
    }
    assert before + timedelta(minutes=14) < expires_at <= datetime.now(UTC) + timedelta(minutes=15)


@pytest.mark.parametrize(
    ("arguments", "expected"),
    [
        ({"amount": "250000", "mint": OTHER_MINT, "idempotency_key": KEY, "purpose": None}, "This mint is not allowed."),
        ({"amount": "1000001", "mint": MINT, "idempotency_key": KEY, "purpose": None}, "The amount exceeds the limit for this mint."),
        ({"amount": "2.5", "mint": MINT, "idempotency_key": KEY, "purpose": None}, GENERIC),
        ({"amount": 250000, "mint": MINT, "idempotency_key": KEY, "purpose": None}, GENERIC),
        ({"amount": "0", "mint": MINT, "idempotency_key": KEY, "purpose": None}, GENERIC),
        ({"amount": "-1", "mint": MINT, "idempotency_key": KEY, "purpose": None}, GENERIC),
        ({"amount": "250000", "mint": MINT, "purpose": None}, GENERIC),
        ({"amount": "250000", "mint": MINT, "idempotency_key": "short", "purpose": None}, GENERIC),
        ({"amount": "250000", "mint": MINT, "idempotency_key": KEY, "purpose": "x" * 501}, GENERIC),
        (
            {"amount": "250000", "mint": MINT, "idempotency_key": KEY, "purpose": None, "destination": OTHER_MINT},
            GENERIC,
        ),
        (
            {"amount": "250000", "mint": MINT, "idempotency_key": KEY, "purpose": None, "network": "solana-mainnet"},
            GENERIC,
        ),
    ],
)
def test_create_payment_request_refuses_arguments_outside_the_policy(arguments, expected) -> None:
    seen = []
    tool = tools_for(lambda request: seen.append(request) or httpx.Response(500), policy())["create_payment_request"]
    assert invoke(tool, arguments) == expected
    assert seen == []


def test_create_payment_request_retries_send_the_same_body() -> None:
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        if len(seen) == 1:
            raise httpx.ReadTimeout(LEAK, request=request)
        return httpx.Response(201, json={"intent": intent("pi_new"), "status": "requires_payment"})

    tool = tools_for(send, policy())["create_payment_request"]
    arguments = {"amount": "250000", "mint": MINT, "idempotency_key": KEY, "purpose": None}
    assert invoke(tool, arguments) == (
        "The payment request outcome is unknown. Retry with the same idempotency_key and arguments."
    )
    assert json.loads(invoke(tool, arguments))["intent_id"] == "pi_new"
    assert invoke(tool, {**arguments, "amount": "1"}) == (
        "This idempotency_key was already used with different arguments."
    )
    assert len(seen) == 2
    assert seen[0].content == seen[1].content
    assert seen[0].headers["Idempotency-Key"] == seen[1].headers["Idempotency-Key"] == KEY


def test_retry_with_an_empty_purpose_resends_the_same_request() -> None:
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(201, json={"intent": intent("pi_fixture", amount="10"), "status": "requires_payment"})

    tool = tools_for(send, policy())["create_payment_request"]
    arguments = {"amount": "10", "mint": MINT, "idempotency_key": KEY, "purpose": ""}
    first, second = invoke(tool, arguments), invoke(tool, arguments)
    assert json.loads(first)["intent_id"] == json.loads(second)["intent_id"] == "pi_fixture"
    assert seen[0].content == seen[1].content


@pytest.mark.parametrize(
    ("response", "expected"),
    [
        (httpx.Response(409, json={"code": "in_progress", "message": LEAK}), "This payment request is still being processed. Retry later with the same idempotency_key and arguments."),
        (httpx.Response(422, json={"code": "conflict", "message": LEAK}), "Payments refused the payment request. An idempotency_key cannot be reused with different arguments."),
        (httpx.Response(500, text=LEAK), "The payment request outcome is unknown. Retry with the same idempotency_key and arguments."),
        (
            httpx.Response(201, json={"intent": intent("pi_new", destination=OTHER_MINT), "status": "requires_payment"}),
            "The payment request outcome is unknown. Retry with the same idempotency_key and arguments.",
        ),
    ],
)
def test_create_payment_request_does_not_pass_upstream_details_to_the_model(response, expected) -> None:
    tool = tools_for(lambda _: response, policy())["create_payment_request"]
    output = invoke(tool, {"amount": "250000", "mint": MINT, "idempotency_key": KEY, "purpose": None})
    assert output == expected
    assert LEAK not in output


@pytest.mark.parametrize(
    "options",
    [
        {"destination": "not-an-address", "max_amounts": {MINT: 1}},
        {"destination": DESTINATION, "max_amounts": {}},
        {"destination": DESTINATION, "max_amounts": {MINT: 0}},
        {"destination": DESTINATION, "max_amounts": {MINT: 1.5}},
        {"destination": DESTINATION, "max_amounts": {"USDC": 1}},
        {"destination": DESTINATION, "max_amounts": {MINT: 1}, "network": "solana-mainnet"},
        {"destination": DESTINATION, "max_amounts": {MINT: 1}, "expires_in": timedelta(0)},
    ],
)
def test_payment_request_policy_rejects_unsafe_configuration(options) -> None:
    with pytest.raises((TypeError, ValueError)):
        PaymentRequestPolicy(**options)


def test_payment_request_policy_is_not_changed_by_its_source_mapping() -> None:
    caps = {MINT: 10}
    configured = PaymentRequestPolicy(destination=DESTINATION, max_amounts=caps)
    caps[OTHER_MINT] = 10
    seen = []
    tool = tools_for(lambda request: seen.append(request) or httpx.Response(500), configured)["create_payment_request"]
    output = invoke(tool, {"amount": "1", "mint": OTHER_MINT, "idempotency_key": KEY, "purpose": None})
    assert output == "This mint is not allowed."
    assert seen == []
