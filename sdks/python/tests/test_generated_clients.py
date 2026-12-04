import json
from http import HTTPStatus

import httpx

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
from tsix._generated.payments.api.health import get_health, get_readiness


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
