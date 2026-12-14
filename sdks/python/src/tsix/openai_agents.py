"""OpenAI Agents SDK tools for TSIX Payments. Install the ``tsix[openai-agents]`` extra."""

import json
from collections.abc import Mapping
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from types import MappingProxyType
from typing import Annotated, Any

from agents import FunctionTool, function_tool
from agents.tool_context import ToolContext
from pydantic import Field

from . import Money
from ._base58 import is_solana_address
from .agent_budget import AgentBudgetError, AgentCredential, read_agent_budget
from .agent_inspection import AgentInspectionError, inspect_agent_transaction
from ._generated.payments import AuthenticatedClient
from ._generated.payments.api.payment_intents import get_payment_intent
from ._generated.payments.models import CreatePaymentIntent, PaymentIntentResponse, SolanaNetwork
from ._generated.payments.types import UNSET
from .payments import create_payment_intent_async

__all__ = ["AgentCredential", "PaymentRequestPolicy", "payment_tools"]

IntentId = Annotated[str, Field(min_length=1, max_length=128, pattern=r"^[A-Za-z0-9_-]+$")]
IdempotencyKey = Annotated[str, Field(min_length=16, max_length=255, pattern=r"^[A-Za-z0-9_-]+$")]
BaseUnits = Annotated[str, Field(pattern=r"^[1-9][0-9]{0,19}$")]
Mint = Annotated[str, Field(pattern=r"^[1-9A-HJ-NP-Za-km-z]{32,44}$")]
Address = Annotated[str, Field(pattern=r"^[1-9A-HJ-NP-Za-km-z]{32,44}$")]
WireTransaction = Annotated[
    str,
    Field(min_length=4, max_length=1644, pattern=r"^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$"),
]
Decimals = Annotated[int, Field(ge=0, le=255)]
Purpose = Annotated[str, Field(max_length=500)]

_READ_ERRORS = {
    401: "Payments rejected the configured credential.",
    403: "The configured credential cannot read this payment.",
    404: "Payment intent was not found.",
    501: "This Payments deployment does not provide intent status.",
}
_CREATE_ERRORS = {
    400: "Payments rejected the payment request as invalid.",
    401: "Payments rejected the configured credential.",
    403: "The configured credential cannot create payment requests.",
    409: "This payment request is still being processed. Retry later with the same idempotency_key and arguments.",
    413: "Payments rejected the payment request as invalid.",
    422: "Payments refused the payment request. An idempotency_key cannot be reused with different arguments.",
    501: "This Payments deployment does not provide payment intents.",
    503: "Payments is unavailable. Retry later with the same idempotency_key and arguments.",
}
_UNKNOWN_OUTCOME = (
    "The payment request outcome is unknown. Retry with the same idempotency_key and arguments."
)


def _reject_unknown_arguments(ctx: ToolContext[Any], expected: set[str]) -> None:
    if not set(json.loads(ctx.tool_arguments)) <= expected:
        raise ValueError("unexpected tool arguments")


@dataclass(frozen=True, slots=True)
class PaymentRequestPolicy:
    """Limits fixed by the developer. The model cannot change any of them."""

    destination: str
    max_amounts: Mapping[str, int | str]
    network: SolanaNetwork = SolanaNetwork.SOLANA_DEVNET
    expires_in: timedelta = timedelta(minutes=15)
    _caps: Mapping[str, int] = field(init=False, repr=False)

    def __post_init__(self) -> None:
        if not is_solana_address(self.destination):
            raise ValueError("destination must be a Solana address")
        if not self.max_amounts:
            raise ValueError("max_amounts must allow at least one mint")
        caps = {mint: Money(cap, mint).amount for mint, cap in self.max_amounts.items()}
        if any(cap == 0 for cap in caps.values()):
            raise ValueError("every mint cap must be positive")
        object.__setattr__(self, "network", SolanaNetwork(self.network))
        if self.expires_in <= timedelta(0):
            raise ValueError("expires_in must be positive")
        object.__setattr__(self, "_caps", MappingProxyType(caps))


def _budget_tool(agent: AgentCredential) -> FunctionTool:
    @function_tool(strict_mode=True)
    async def get_budget(ctx: ToolContext[Any]) -> str:
        """Read this agent's TSIX spending limits per mint.

        Amounts are integer base units as decimal strings. window_slots is the window length in
        slots, or null for a limit that never resets.
        """
        _reject_unknown_arguments(ctx, set())
        try:
            return json.dumps(await read_agent_budget(agent))
        except AgentBudgetError as error:
            return str(error)

    return get_budget


def _inspect_tool(agent: AgentCredential) -> FunctionTool:
    @function_tool(strict_mode=True)
    async def inspect_transaction(
        ctx: ToolContext[Any],
        transaction: WireTransaction,
        payer: Address,
        source_token_account: Address,
        destination_token_account: Address,
        mint: Mint,
        amount: BaseUnits,
        decimals: Decimals,
    ) -> str:
        """Check a Solana wire transaction against the payment it declares and this agent's TSIX policy.

        Call it before anyone signs the transaction. Returns verdict allow or deny with reason codes.
        Read-only: it never signs or sends. allow is a pre-check; the on-chain program enforces the
        policy again.

        Args:
            transaction: Wire transaction in standard base64.
            payer: Fee payer; for a Swig payment, the agent's Swig role authority.
            source_token_account: Token account the transfer debits.
            destination_token_account: Token account the transfer credits.
            mint: Token mint of the transfer.
            amount: Integer amount in the mint's base units, as a decimal string.
            decimals: Decimals of the mint.
        """
        intent = {
            "payer": payer,
            "source_token_account": source_token_account,
            "destination_token_account": destination_token_account,
            "mint": mint,
            "amount": amount,
            "decimals": decimals,
        }
        _reject_unknown_arguments(ctx, {"transaction", *intent})
        try:
            return json.dumps(await inspect_agent_transaction(agent, transaction, intent))
        except AgentInspectionError as error:
            return str(error)
        except (TypeError, ValueError):
            return "The tool arguments are invalid."

    return inspect_transaction


def payment_tools(
    client: AuthenticatedClient,
    *,
    payment_requests: PaymentRequestPolicy | None = None,
    agent: AgentCredential | None = None,
) -> list[FunctionTool]:
    """Return TSIX tools for an Agent. Payment request creation needs an explicit policy.

    ``get_budget`` and ``inspect_transaction`` are added only when ``agent`` is set; they read that
    agent's own budget and check a wire transaction against its declared payment and policy. Neither
    signs nor sends a transaction.
    """
    extra = [] if agent is None else [_budget_tool(agent), _inspect_tool(agent)]

    @function_tool(strict_mode=True)
    async def get_payment_status(ctx: ToolContext[Any], intent_id: IntentId) -> str:
        """Read the current status of a TSIX payment intent.

        Args:
            intent_id: The payment intent ID.
        """
        _reject_unknown_arguments(ctx, {"intent_id"})
        try:
            response = await get_payment_intent.asyncio_detailed(intent_id, client=client)
        except Exception:
            return "Payment status is unavailable."
        parsed = response.parsed
        if response.status_code != 200 or not isinstance(parsed, PaymentIntentResponse):
            return _READ_ERRORS.get(response.status_code, "Payment status is unavailable.")
        if parsed.intent.intent_id != intent_id:
            return "Payment status is unavailable."
        return json.dumps({"intent_id": intent_id, "status": parsed.status.value})

    if payment_requests is None:
        return [get_payment_status, *extra]
    policy = payment_requests
    sent: dict[str, CreatePaymentIntent] = {}
    allowed = ", ".join(f"{mint} (at most {cap} base units)" for mint, cap in policy._caps.items())

    @function_tool(
        strict_mode=True,
        description_override=(
            "Create a TSIX payment request for the merchant's fixed destination. "
            f"Network: {policy.network.value}. Allowed mints: {allowed}. "
            "Generate a new random idempotency_key for each new request and reuse it only "
            "to retry the same request."
        ),
    )
    async def create_payment_request(
        ctx: ToolContext[Any],
        amount: BaseUnits, mint: Mint, idempotency_key: IdempotencyKey, purpose: Purpose | None
    ) -> str:
        """Create a payment request.

        Args:
            amount: Integer amount in the mint's base units, as a decimal string.
            mint: The token mint address. Must be one of the allowed mints.
            idempotency_key: Unique key for this request, for example a UUID.
            purpose: Optional short description shown to the payer.
        """
        _reject_unknown_arguments(ctx, {"amount", "mint", "idempotency_key", "purpose"})
        cap = policy._caps.get(mint)
        if cap is None:
            return "This mint is not allowed."
        if int(amount) > cap:
            return "The amount exceeds the limit for this mint."
        previous = sent.get(idempotency_key)
        if previous is not None:
            same = (previous.amount, previous.asset, previous.purpose or None) == (amount, mint, purpose or None)
            if not same:
                return "This idempotency_key was already used with different arguments."
            body = previous
        else:
            body = CreatePaymentIntent(
                amount=amount,
                asset=mint,
                network=policy.network,
                destination=policy.destination,
                expires_at=datetime.now(UTC).replace(microsecond=0) + policy.expires_in,
                purpose=UNSET if purpose is None else purpose,
            )
            sent[idempotency_key] = body
        try:
            response = await create_payment_intent_async(
                client=client, body=body, idempotency_key=idempotency_key
            )
        except Exception:
            return _UNKNOWN_OUTCOME
        parsed = response.parsed
        if response.status_code != 201 or not isinstance(parsed, PaymentIntentResponse):
            return _CREATE_ERRORS.get(response.status_code, _UNKNOWN_OUTCOME)
        intent = parsed.intent
        if (intent.amount, intent.asset, intent.destination, intent.network, intent.idempotency_key) != (
            amount, mint, policy.destination, policy.network, idempotency_key
        ):
            return _UNKNOWN_OUTCOME
        return json.dumps(
            {
                "intent_id": intent.intent_id,
                "status": parsed.status.value,
                "amount": intent.amount,
                "mint": intent.asset,
                "network": intent.network.value,
                "destination": intent.destination,
                "expires_at": intent.expires_at.isoformat(),
            }
        )

    return [get_payment_status, create_payment_request, *extra]
