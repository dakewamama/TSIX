from http import HTTPStatus
from typing import Any
from urllib.parse import quote

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.payment_error import PaymentError
from ...models.webhook_endpoint import WebhookEndpoint
from ...types import Response


def _get_kwargs(
    endpoint_id: str,
    *,
    idempotency_key: str,
) -> dict[str, Any]:
    headers: dict[str, Any] = {}
    headers["Idempotency-Key"] = idempotency_key

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/v1/webhook_endpoints/{endpoint_id}/disable".format(
            endpoint_id=quote(str(endpoint_id), safe=""),
        ),
    }

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: AuthenticatedClient | Client, response: httpx.Response
) -> PaymentError | WebhookEndpoint | None:
    if response.status_code == 200:
        response_200 = WebhookEndpoint.from_dict(response.json())

        return response_200

    if response.status_code == 400:
        response_400 = PaymentError.from_dict(response.json())

        return response_400

    if response.status_code == 401:
        response_401 = PaymentError.from_dict(response.json())

        return response_401

    if response.status_code == 403:
        response_403 = PaymentError.from_dict(response.json())

        return response_403

    if response.status_code == 404:
        response_404 = PaymentError.from_dict(response.json())

        return response_404

    if response.status_code == 409:
        response_409 = PaymentError.from_dict(response.json())

        return response_409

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
    endpoint_id: str,
    *,
    client: AuthenticatedClient,
    idempotency_key: str,
) -> Response[PaymentError | WebhookEndpoint]:
    """Disable a webhook endpoint

     Requires webhooks:write. A disabled endpoint receives no new events, and its pending deliveries fail
    without another attempt.

    Args:
        endpoint_id (str):
        idempotency_key (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[PaymentError | WebhookEndpoint]
    """

    kwargs = _get_kwargs(
        endpoint_id=endpoint_id,
        idempotency_key=idempotency_key,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    endpoint_id: str,
    *,
    client: AuthenticatedClient,
    idempotency_key: str,
) -> PaymentError | WebhookEndpoint | None:
    """Disable a webhook endpoint

     Requires webhooks:write. A disabled endpoint receives no new events, and its pending deliveries fail
    without another attempt.

    Args:
        endpoint_id (str):
        idempotency_key (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        PaymentError | WebhookEndpoint
    """

    return sync_detailed(
        endpoint_id=endpoint_id,
        client=client,
        idempotency_key=idempotency_key,
    ).parsed


async def asyncio_detailed(
    endpoint_id: str,
    *,
    client: AuthenticatedClient,
    idempotency_key: str,
) -> Response[PaymentError | WebhookEndpoint]:
    """Disable a webhook endpoint

     Requires webhooks:write. A disabled endpoint receives no new events, and its pending deliveries fail
    without another attempt.

    Args:
        endpoint_id (str):
        idempotency_key (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[PaymentError | WebhookEndpoint]
    """

    kwargs = _get_kwargs(
        endpoint_id=endpoint_id,
        idempotency_key=idempotency_key,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    endpoint_id: str,
    *,
    client: AuthenticatedClient,
    idempotency_key: str,
) -> PaymentError | WebhookEndpoint | None:
    """Disable a webhook endpoint

     Requires webhooks:write. A disabled endpoint receives no new events, and its pending deliveries fail
    without another attempt.

    Args:
        endpoint_id (str):
        idempotency_key (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        PaymentError | WebhookEndpoint
    """

    return (
        await asyncio_detailed(
            endpoint_id=endpoint_id,
            client=client,
            idempotency_key=idempotency_key,
        )
    ).parsed
