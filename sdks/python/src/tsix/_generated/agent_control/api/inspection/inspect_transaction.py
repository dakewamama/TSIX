from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.inspect_transaction import InspectTransaction
from ...models.transaction_inspection import TransactionInspection
from ...types import Response


def _get_kwargs(
    organization_id: str,
    agent_id: str,
    *,
    body: InspectTransaction,
    x_tsix_timestamp: str,
    x_tsix_nonce: str,
    x_tsix_signature: str,
) -> dict[str, Any]:
    headers: dict[str, Any] = {}
    headers["X-TSIX-Timestamp"] = x_tsix_timestamp

    headers["X-TSIX-Nonce"] = x_tsix_nonce

    headers["X-TSIX-Signature"] = x_tsix_signature

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/v1/organizations/{organization_id}/agents/{agent_id}/inspections".format(
            organization_id=quote(str(organization_id), safe=""),
            agent_id=quote(str(agent_id), safe=""),
        ),
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: AuthenticatedClient | Client, response: httpx.Response
) -> Any | TransactionInspection | None:
    if response.status_code == 200:
        response_200 = TransactionInspection.from_dict(response.json())

        return response_200

    if response.status_code == 400:
        response_400 = cast(Any, None)
        return response_400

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
) -> Response[Any | TransactionInspection]:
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
    body: InspectTransaction,
    x_tsix_timestamp: str,
    x_tsix_nonce: str,
    x_tsix_signature: str,
) -> Response[Any | TransactionInspection]:
    """Inspect a transaction before signing

     Verifies the signed request and consumes its nonce. Decodes the transaction and checks it against
    the declared payment and the agent's policy, read from the policy mirror of its own organization.
    Allows only a single TransferChecked that matches the declared payment exactly, within a mint and
    per-payment limit of the policy, alongside optional compute budget instructions. The transfer is
    either a direct instruction authorized by the payer, or the only inner instruction of a Swig SignV2
    for the agent's bound Swig account and role, signed by the bound role authority as fee payer,
    authorized by the Swig wallet address and debiting the wallet's associated token account for the
    mint. Any other program, Swig instruction or inner instruction is denied. A transaction that passes
    these checks is then simulated over Solana RPC at finalized commitment, without signature
    verification and with the bank's recent blockhash. A failing simulation denies. The source token
    account must lose exactly the amount and the destination token account must gain exactly the amount,
    measured from the pre- and post-simulation balances of the same simulation; any other change to
    either account denies, so a Token-2022 transfer fee that credits less than the amount denies. Read-
    only: nothing is signed or sent. On-chain state stays authoritative.

    Args:
        organization_id (str):
        agent_id (str):
        x_tsix_timestamp (str):
        x_tsix_nonce (str):
        x_tsix_signature (str):
        body (InspectTransaction):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Any | TransactionInspection]
    """

    kwargs = _get_kwargs(
        organization_id=organization_id,
        agent_id=agent_id,
        body=body,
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
    body: InspectTransaction,
    x_tsix_timestamp: str,
    x_tsix_nonce: str,
    x_tsix_signature: str,
) -> Any | TransactionInspection | None:
    """Inspect a transaction before signing

     Verifies the signed request and consumes its nonce. Decodes the transaction and checks it against
    the declared payment and the agent's policy, read from the policy mirror of its own organization.
    Allows only a single TransferChecked that matches the declared payment exactly, within a mint and
    per-payment limit of the policy, alongside optional compute budget instructions. The transfer is
    either a direct instruction authorized by the payer, or the only inner instruction of a Swig SignV2
    for the agent's bound Swig account and role, signed by the bound role authority as fee payer,
    authorized by the Swig wallet address and debiting the wallet's associated token account for the
    mint. Any other program, Swig instruction or inner instruction is denied. A transaction that passes
    these checks is then simulated over Solana RPC at finalized commitment, without signature
    verification and with the bank's recent blockhash. A failing simulation denies. The source token
    account must lose exactly the amount and the destination token account must gain exactly the amount,
    measured from the pre- and post-simulation balances of the same simulation; any other change to
    either account denies, so a Token-2022 transfer fee that credits less than the amount denies. Read-
    only: nothing is signed or sent. On-chain state stays authoritative.

    Args:
        organization_id (str):
        agent_id (str):
        x_tsix_timestamp (str):
        x_tsix_nonce (str):
        x_tsix_signature (str):
        body (InspectTransaction):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Any | TransactionInspection
    """

    return sync_detailed(
        organization_id=organization_id,
        agent_id=agent_id,
        client=client,
        body=body,
        x_tsix_timestamp=x_tsix_timestamp,
        x_tsix_nonce=x_tsix_nonce,
        x_tsix_signature=x_tsix_signature,
    ).parsed


async def asyncio_detailed(
    organization_id: str,
    agent_id: str,
    *,
    client: AuthenticatedClient | Client,
    body: InspectTransaction,
    x_tsix_timestamp: str,
    x_tsix_nonce: str,
    x_tsix_signature: str,
) -> Response[Any | TransactionInspection]:
    """Inspect a transaction before signing

     Verifies the signed request and consumes its nonce. Decodes the transaction and checks it against
    the declared payment and the agent's policy, read from the policy mirror of its own organization.
    Allows only a single TransferChecked that matches the declared payment exactly, within a mint and
    per-payment limit of the policy, alongside optional compute budget instructions. The transfer is
    either a direct instruction authorized by the payer, or the only inner instruction of a Swig SignV2
    for the agent's bound Swig account and role, signed by the bound role authority as fee payer,
    authorized by the Swig wallet address and debiting the wallet's associated token account for the
    mint. Any other program, Swig instruction or inner instruction is denied. A transaction that passes
    these checks is then simulated over Solana RPC at finalized commitment, without signature
    verification and with the bank's recent blockhash. A failing simulation denies. The source token
    account must lose exactly the amount and the destination token account must gain exactly the amount,
    measured from the pre- and post-simulation balances of the same simulation; any other change to
    either account denies, so a Token-2022 transfer fee that credits less than the amount denies. Read-
    only: nothing is signed or sent. On-chain state stays authoritative.

    Args:
        organization_id (str):
        agent_id (str):
        x_tsix_timestamp (str):
        x_tsix_nonce (str):
        x_tsix_signature (str):
        body (InspectTransaction):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Any | TransactionInspection]
    """

    kwargs = _get_kwargs(
        organization_id=organization_id,
        agent_id=agent_id,
        body=body,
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
    body: InspectTransaction,
    x_tsix_timestamp: str,
    x_tsix_nonce: str,
    x_tsix_signature: str,
) -> Any | TransactionInspection | None:
    """Inspect a transaction before signing

     Verifies the signed request and consumes its nonce. Decodes the transaction and checks it against
    the declared payment and the agent's policy, read from the policy mirror of its own organization.
    Allows only a single TransferChecked that matches the declared payment exactly, within a mint and
    per-payment limit of the policy, alongside optional compute budget instructions. The transfer is
    either a direct instruction authorized by the payer, or the only inner instruction of a Swig SignV2
    for the agent's bound Swig account and role, signed by the bound role authority as fee payer,
    authorized by the Swig wallet address and debiting the wallet's associated token account for the
    mint. Any other program, Swig instruction or inner instruction is denied. A transaction that passes
    these checks is then simulated over Solana RPC at finalized commitment, without signature
    verification and with the bank's recent blockhash. A failing simulation denies. The source token
    account must lose exactly the amount and the destination token account must gain exactly the amount,
    measured from the pre- and post-simulation balances of the same simulation; any other change to
    either account denies, so a Token-2022 transfer fee that credits less than the amount denies. Read-
    only: nothing is signed or sent. On-chain state stays authoritative.

    Args:
        organization_id (str):
        agent_id (str):
        x_tsix_timestamp (str):
        x_tsix_nonce (str):
        x_tsix_signature (str):
        body (InspectTransaction):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Any | TransactionInspection
    """

    return (
        await asyncio_detailed(
            organization_id=organization_id,
            agent_id=agent_id,
            client=client,
            body=body,
            x_tsix_timestamp=x_tsix_timestamp,
            x_tsix_nonce=x_tsix_nonce,
            x_tsix_signature=x_tsix_signature,
        )
    ).parsed
