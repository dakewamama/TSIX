from http import HTTPStatus
from typing import Any

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.create_webhook_endpoint import CreateWebhookEndpoint
from ...models.payment_error import PaymentError
from ...models.webhook_endpoint import WebhookEndpoint
from ...types import Response


def _get_kwargs(
    *,
    body: CreateWebhookEndpoint,
    idempotency_key: str,
) -> dict[str, Any]:
    headers: dict[str, Any] = {}
    headers["Idempotency-Key"] = idempotency_key

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/v1/webhook_endpoints",
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: AuthenticatedClient | Client, response: httpx.Response
) -> PaymentError | WebhookEndpoint | None:
    if response.status_code == 201:
        response_201 = WebhookEndpoint.from_dict(response.json())

        return response_201

    if response.status_code == 400:
        response_400 = PaymentError.from_dict(response.json())

        return response_400

    if response.status_code == 401:
        response_401 = PaymentError.from_dict(response.json())

        return response_401

    if response.status_code == 403:
        response_403 = PaymentError.from_dict(response.json())

        return response_403

    if response.status_code == 409:
        response_409 = PaymentError.from_dict(response.json())

        return response_409

    if response.status_code == 413:
        response_413 = PaymentError.from_dict(response.json())

        return response_413

    if response.status_code == 422:
        response_422 = PaymentError.from_dict(response.json())

        return response_422

    if response.status_code == 429:
        response_429 = PaymentError.from_dict(response.json())

        return response_429

    if response.status_code == 501:
        response_501 = PaymentError.from_dict(response.json())

        return response_501

    if response.status_code == 503:
        response_503 = PaymentError.from_dict(response.json())

        return response_503

    if client.raise_on_unexpected_status:
        raise errors.UnexpectedStatus(response.status_code, response.content)
    else:
        return None


def _build_response(
    *, client: AuthenticatedClient | Client, response: httpx.Response
) -> Response[PaymentError | WebhookEndpoint]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient,
    body: CreateWebhookEndpoint,
    idempotency_key: str,
) -> Response[PaymentError | WebhookEndpoint]:
    """Register a webhook endpoint

     Requires webhooks:write. The endpoint receives every event of the authenticated organization and key
    mode, signed with Standard Webhooks v1 headers. The URL must use https and resolve only to public
    addresses. Read the signing secret with getWebhookEndpointSecret.

    Args:
        idempotency_key (str):
        body (CreateWebhookEndpoint):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[PaymentError | WebhookEndpoint]
    """

    kwargs = _get_kwargs(
        body=body,
        idempotency_key=idempotency_key,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: AuthenticatedClient,
    body: CreateWebhookEndpoint,
    idempotency_key: str,
) -> PaymentError | WebhookEndpoint | None:
    """Register a webhook endpoint

     Requires webhooks:write. The endpoint receives every event of the authenticated organization and key
    mode, signed with Standard Webhooks v1 headers. The URL must use https and resolve only to public
    addresses. Read the signing secret with getWebhookEndpointSecret.

    Args:
        idempotency_key (str):
        body (CreateWebhookEndpoint):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        PaymentError | WebhookEndpoint
    """

    return sync_detailed(
        client=client,
        body=body,
        idempotency_key=idempotency_key,
    ).parsed


async def asyncio_detailed(
    *,
    client: AuthenticatedClient,
    body: CreateWebhookEndpoint,
    idempotency_key: str,
) -> Response[PaymentError | WebhookEndpoint]:
    """Register a webhook endpoint

     Requires webhooks:write. The endpoint receives every event of the authenticated organization and key
    mode, signed with Standard Webhooks v1 headers. The URL must use https and resolve only to public
    addresses. Read the signing secret with getWebhookEndpointSecret.

    Args:
        idempotency_key (str):
        body (CreateWebhookEndpoint):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[PaymentError | WebhookEndpoint]
    """

    kwargs = _get_kwargs(
        body=body,
        idempotency_key=idempotency_key,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: AuthenticatedClient,
    body: CreateWebhookEndpoint,
    idempotency_key: str,
) -> PaymentError | WebhookEndpoint | None:
    """Register a webhook endpoint

     Requires webhooks:write. The endpoint receives every event of the authenticated organization and key
    mode, signed with Standard Webhooks v1 headers. The URL must use https and resolve only to public
    addresses. Read the signing secret with getWebhookEndpointSecret.

    Args:
        idempotency_key (str):
        body (CreateWebhookEndpoint):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        PaymentError | WebhookEndpoint
    """

    return (
        await asyncio_detailed(
            client=client,
            body=body,
            idempotency_key=idempotency_key,
        )
    ).parsed
