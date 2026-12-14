import asyncio
import importlib.util
import json
from pathlib import Path

import httpx
import pytest
from agents import ModelResponse, RunConfig, Runner, Usage
from agents.models.interface import Model
from openai.types.responses import ResponseFunctionToolCall, ResponseOutputMessage, ResponseOutputText

from tsix._generated.payments import AuthenticatedClient

EXAMPLE = Path(__file__).resolve().parents[1] / "examples" / "openai_agents_payments.py"
MINT = "So11111111111111111111111111111111111111112"
DESTINATION = "11111111111111111111111111111111"


@pytest.fixture
def example(monkeypatch):
    monkeypatch.delenv("OPENAI_API_KEY", raising=False)
    spec = importlib.util.spec_from_file_location("openai_agents_payments", EXAMPLE)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ScriptedModel(Model):
    def __init__(self, call: ResponseFunctionToolCall) -> None:
        self.call = call
        self.inputs = []

    async def get_response(self, system_instructions, input, *args, **kwargs) -> ModelResponse:
        self.inputs.append(input)
        if len(self.inputs) == 1:
            return ModelResponse(output=[self.call], usage=Usage(), response_id=None)
        text = ResponseOutputText(type="output_text", text="done", annotations=[])
        message = ResponseOutputMessage(
            id="msg_1", type="message", role="assistant", status="completed", content=[text]
        )
        return ModelResponse(output=[message], usage=Usage(), response_id=None)

    def stream_response(self, *args, **kwargs):
        raise NotImplementedError


def test_example_agent_calls_the_status_tool_through_the_runner(example) -> None:
    seen = []

    def send(request: httpx.Request) -> httpx.Response:
        seen.append((request.method, request.url.raw_path, request.headers["Authorization"]))
        intent = {
            "intent_id": "pi_fixture",
            "revision": 1,
            "organization_id": "org_fixture",
            "amount": "250000",
            "asset": MINT,
            "network": "solana-devnet",
            "destination": DESTINATION,
            "expires_at": "2030-01-01T00:00:00Z",
            "idempotency_key": "fixture-idempotency-key",
            "payment_mode": "immediate",
        }
        return httpx.Response(200, json={"intent": intent, "status": "processing"})

    client = AuthenticatedClient(
        base_url="https://payments.example",
        token="fixture-merchant",
        httpx_args={"transport": httpx.MockTransport(send)},
    )
    agent = example.build_agent(client)
    assert [tool.name for tool in agent.tools] == ["get_payment_status"]
    model = ScriptedModel(
        ResponseFunctionToolCall(
            type="function_call",
            call_id="call_1",
            name="get_payment_status",
            arguments=json.dumps({"intent_id": "pi_fixture"}),
        )
    )
    agent.model = model
    result = asyncio.run(Runner.run(
        agent, "What is the status of pi_fixture?", run_config=RunConfig(tracing_disabled=True)
    ))
    assert result.final_output == "done"
    assert seen == [("GET", b"/v1/payment_intents/pi_fixture", "Bearer fixture-merchant")]
    [output] = [item for item in model.inputs[1] if item.get("type") == "function_call_output"]
    assert output["call_id"] == "call_1"
    assert json.loads(output["output"]) == {"intent_id": "pi_fixture", "status": "processing"}


def test_example_adds_payment_requests_only_with_a_full_policy(example) -> None:
    client = AuthenticatedClient(base_url="https://payments.example", token="fixture-merchant")
    assert example.payment_request_policy({}) is None
    policy = example.payment_request_policy(
        {
            "TSIX_PAYMENT_DESTINATION": DESTINATION,
            "TSIX_PAYMENT_MINT": MINT,
            "TSIX_PAYMENT_MAX_AMOUNT": "1000000",
        }
    )
    tools = [tool.name for tool in example.build_agent(client, policy).tools]
    assert tools == ["get_payment_status", "create_payment_request"]
    with pytest.raises((TypeError, ValueError)):
        example.payment_request_policy({"TSIX_PAYMENT_MINT": MINT})


@pytest.mark.parametrize(
    "url",
    [
        "http://payments.example",
        "http://localhost.example",
        "https://user:secret@payments.example",
        "https://payments.example/?token=x",
        "ftp://127.0.0.1",
        "",
    ],
)
def test_example_rejects_unsafe_payments_endpoints(example, url) -> None:
    with pytest.raises(ValueError):
        example.payments_base_url(url)


def test_example_accepts_https_and_loopback_endpoints(example) -> None:
    assert example.payments_base_url("https://payments.example/") == "https://payments.example"
    assert example.payments_base_url("http://127.0.0.1:8080") == "http://127.0.0.1:8080"
