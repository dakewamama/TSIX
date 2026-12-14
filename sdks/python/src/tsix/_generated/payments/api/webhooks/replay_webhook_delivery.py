from http import HTTPStatus
from typing import Any
from urllib.parse import quote

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.payment_error import PaymentError
from ...models.webhook_delivery import WebhookDelivery
from ...types import Response


def _get_kwargs(
    delivery_id: str,
    *,
    idempotency_key: str,
) -> dict[str, Any]:
    headers: dict[str, Any] = {}
    headers["Idempotency-Key"] = idempotency_key

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/v1/webhook_deliveries/{delivery_id}/replay".format(
            delivery_id=quote(str(delivery_id), safe=""),
        ),
    }

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: AuthenticatedClient | Client, response: httpx.Response
) -> PaymentError | WebhookDelivery | None:
    if response.status_code == 202:
        response_202 = WebhookDelivery.from_dict(response.json())

        return response_202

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
) -> Response[PaymentError | WebhookDelivery]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    delivery_id: str,
    *,
    client: AuthenticatedClient,
    idempotency_key: str,
) -> Response[PaymentError | WebhookDelivery]:
    """Replay a completed delivery

     Requires webhooks:write. Sends the same body with the same webhook-id again as a new delivery with
    its own retries. A replay is outside the per-object order, so consumers deduplicate on webhook-id.

    Args:
        delivery_id (str): Delivery identifier as a decimal string.
        idempotency_key (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[PaymentError | WebhookDelivery]
    """

    kwargs = _get_kwargs(
        delivery_id=delivery_id,
        idempotency_key=idempotency_key,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    delivery_id: str,
    *,
    client: AuthenticatedClient,
    idempotency_key: str,
) -> PaymentError | WebhookDelivery | None:
    """Replay a completed delivery

     Requires webhooks:write. Sends the same body with the same webhook-id again as a new delivery with
    its own retries. A replay is outside the per-object order, so consumers deduplicate on webhook-id.

    Args:
        delivery_id (str): Delivery identifier as a decimal string.
        idempotency_key (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        PaymentError | WebhookDelivery
    """

    return sync_detailed(
        delivery_id=delivery_id,
        client=client,
        idempotency_key=idempotency_key,
    ).parsed


async def asyncio_detailed(
    delivery_id: str,
    *,
    client: AuthenticatedClient,
    idempotency_key: str,
) -> Response[PaymentError | WebhookDelivery]:
    """Replay a completed delivery

     Requires webhooks:write. Sends the same body with the same webhook-id again as a new delivery with
    its own retries. A replay is outside the per-object order, so consumers deduplicate on webhook-id.

    Args:
        delivery_id (str): Delivery identifier as a decimal string.
        idempotency_key (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[PaymentError | WebhookDelivery]
    """

    kwargs = _get_kwargs(
        delivery_id=delivery_id,
        idempotency_key=idempotency_key,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    delivery_id: str,
    *,
    client: AuthenticatedClient,
    idempotency_key: str,
) -> PaymentError | WebhookDelivery | None:
    """Replay a completed delivery

     Requires webhooks:write. Sends the same body with the same webhook-id again as a new delivery with
    its own retries. A replay is outside the per-object order, so consumers deduplicate on webhook-id.

    Args:
        delivery_id (str): Delivery identifier as a decimal string.
        idempotency_key (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        PaymentError | WebhookDelivery
    """

    return (
        await asyncio_detailed(
            delivery_id=delivery_id,
            client=client,
            idempotency_key=idempotency_key,
        )
    ).parsed
