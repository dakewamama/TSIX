from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.agent_budget import AgentBudget
from ...types import Response


def _get_kwargs(
    organization_id: str,
    agent_id: str,
    *,
    x_tsix_timestamp: str,
    x_tsix_nonce: str,
    x_tsix_signature: str,
) -> dict[str, Any]:
    headers: dict[str, Any] = {}
    headers["X-TSIX-Timestamp"] = x_tsix_timestamp

    headers["X-TSIX-Nonce"] = x_tsix_nonce

    headers["X-TSIX-Signature"] = x_tsix_signature

    _kwargs: dict[str, Any] = {
        "method": "get",
        "url": "/v1/organizations/{organization_id}/agents/{agent_id}/budget".format(
            organization_id=quote(str(organization_id), safe=""),
            agent_id=quote(str(agent_id), safe=""),
        ),
    }

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: AuthenticatedClient | Client, response: httpx.Response
) -> AgentBudget | Any | None:
    if response.status_code == 200:
        response_200 = AgentBudget.from_dict(response.json())

        return response_200

    if response.status_code == 401:
        response_401 = cast(Any, None)
        return response_401

    if response.status_code == 404:
        response_404 = cast(Any, None)
        return response_404

    if response.status_code == 503:
        response_503 = cast(Any, None)
        return response_503

    if client.raise_on_unexpected_status:
        raise errors.UnexpectedStatus(response.status_code, response.content)
    else:
        return None


def _build_response(
    *, client: AuthenticatedClient | Client, response: httpx.Response
) -> Response[AgentBudget | Any]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    organization_id: str,
    agent_id: str,
    *,
    client: AuthenticatedClient | Client,
    x_tsix_timestamp: str,
    x_tsix_nonce: str,
    x_tsix_signature: str,
) -> Response[AgentBudget | Any]:
    """Read the authenticated agent budget

     Verifies the signed request and consumes its nonce. Returns the agent's spending limits per mint in
    integer base units, read from the policy mirror of its own organization. On-chain state stays
    authoritative.

    Args:
        organization_id (str):
        agent_id (str):
        x_tsix_timestamp (str):
        x_tsix_nonce (str):
        x_tsix_signature (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[AgentBudget | Any]
    """

    kwargs = _get_kwargs(
        organization_id=organization_id,
        agent_id=agent_id,
        x_tsix_timestamp=x_tsix_timestamp,
        x_tsix_nonce=x_tsix_nonce,
        x_tsix_signature=x_tsix_signature,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    organization_id: str,
    agent_id: str,
    *,
    client: AuthenticatedClient | Client,
    x_tsix_timestamp: str,
    x_tsix_nonce: str,
    x_tsix_signature: str,
) -> AgentBudget | Any | None:
    """Read the authenticated agent budget

     Verifies the signed request and consumes its nonce. Returns the agent's spending limits per mint in
    integer base units, read from the policy mirror of its own organization. On-chain state stays
    authoritative.

    Args:
        organization_id (str):
        agent_id (str):
        x_tsix_timestamp (str):
        x_tsix_nonce (str):
        x_tsix_signature (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        AgentBudget | Any
    """

    return sync_detailed(
        organization_id=organization_id,
        agent_id=agent_id,
        client=client,
        x_tsix_timestamp=x_tsix_timestamp,
        x_tsix_nonce=x_tsix_nonce,
        x_tsix_signature=x_tsix_signature,
    ).parsed


async def asyncio_detailed(
    organization_id: str,
    agent_id: str,
    *,
    client: AuthenticatedClient | Client,
    x_tsix_timestamp: str,
    x_tsix_nonce: str,
    x_tsix_signature: str,
) -> Response[AgentBudget | Any]:
    """Read the authenticated agent budget

     Verifies the signed request and consumes its nonce. Returns the agent's spending limits per mint in
    integer base units, read from the policy mirror of its own organization. On-chain state stays
    authoritative.

    Args:
        organization_id (str):
        agent_id (str):
        x_tsix_timestamp (str):
        x_tsix_nonce (str):
        x_tsix_signature (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[AgentBudget | Any]
    """

    kwargs = _get_kwargs(
        organization_id=organization_id,
        agent_id=agent_id,
        x_tsix_timestamp=x_tsix_timestamp,
        x_tsix_nonce=x_tsix_nonce,
        x_tsix_signature=x_tsix_signature,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    organization_id: str,
    agent_id: str,
    *,
    client: AuthenticatedClient | Client,
    x_tsix_timestamp: str,
    x_tsix_nonce: str,
    x_tsix_signature: str,
) -> AgentBudget | Any | None:
    """Read the authenticated agent budget

     Verifies the signed request and consumes its nonce. Returns the agent's spending limits per mint in
    integer base units, read from the policy mirror of its own organization. On-chain state stays
    authoritative.

    Args:
        organization_id (str):
        agent_id (str):
        x_tsix_timestamp (str):
        x_tsix_nonce (str):
        x_tsix_signature (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        AgentBudget | Any
    """

    return (
        await asyncio_detailed(
            organization_id=organization_id,
            agent_id=agent_id,
            client=client,
            x_tsix_timestamp=x_tsix_timestamp,
            x_tsix_nonce=x_tsix_nonce,
            x_tsix_signature=x_tsix_signature,
        )
    ).parsed
