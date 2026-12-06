from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.agent_identity import AgentIdentity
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
        "url": "/v1/organizations/{organization_id}/agents/{agent_id}".format(
            organization_id=quote(str(organization_id), safe=""),
            agent_id=quote(str(agent_id), safe=""),
        ),
    }

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: AuthenticatedClient | Client, response: httpx.Response
) -> AgentIdentity | Any | None:
    if response.status_code == 200:
        response_200 = AgentIdentity.from_dict(response.json())

        return response_200

    if response.status_code == 401:
        response_401 = cast(Any, None)
        return response_401

    if response.status_code == 503:
        response_503 = cast(Any, None)
        return response_503

    if client.raise_on_unexpected_status:
        raise errors.UnexpectedStatus(response.status_code, response.content)
    else:
        return None


def _build_response(
    *, client: AuthenticatedClient | Client, response: httpx.Response
) -> Response[AgentIdentity | Any]:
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
) -> Response[AgentIdentity | Any]:
    """Read the authenticated agent identity

     Verifies the signed request and consumes its nonce. Registration grants no transfer permission.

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
        Response[AgentIdentity | Any]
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
) -> AgentIdentity | Any | None:
    """Read the authenticated agent identity

     Verifies the signed request and consumes its nonce. Registration grants no transfer permission.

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
        AgentIdentity | Any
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
) -> Response[AgentIdentity | Any]:
    """Read the authenticated agent identity

     Verifies the signed request and consumes its nonce. Registration grants no transfer permission.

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
        Response[AgentIdentity | Any]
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
) -> AgentIdentity | Any | None:
    """Read the authenticated agent identity

     Verifies the signed request and consumes its nonce. Registration grants no transfer permission.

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
        AgentIdentity | Any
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
