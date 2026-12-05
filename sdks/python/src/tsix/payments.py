"""Payment SDK operations with client-side idempotency defaults."""

from uuid import uuid4

from ._generated.payments import AuthenticatedClient
from ._generated.payments.api.payment_intents import create_payment_intent as _create
from ._generated.payments.models import CreatePaymentIntent, PaymentError, PaymentIntentResponse
from ._generated.payments.types import Response


def create_payment_intent(
    *,
    client: AuthenticatedClient,
    body: CreatePaymentIntent,
    idempotency_key: str | None = None,
) -> Response[PaymentError | PaymentIntentResponse]:
    """Create an intent. For retries, supply the same idempotency_key and body."""
    key = str(uuid4()) if idempotency_key is None else idempotency_key
    return _create.sync_detailed(client=client, body=body, idempotency_key=key)


async def create_payment_intent_async(
    *,
    client: AuthenticatedClient,
    body: CreatePaymentIntent,
    idempotency_key: str | None = None,
) -> Response[PaymentError | PaymentIntentResponse]:
    """Create an intent asynchronously with the same idempotency contract."""
    key = str(uuid4()) if idempotency_key is None else idempotency_key
    return await _create.asyncio_detailed(client=client, body=body, idempotency_key=key)
