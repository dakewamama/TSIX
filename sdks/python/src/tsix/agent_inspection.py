"""Signed transaction inspections from Agent Control."""

import json
import re
from collections.abc import Mapping
from typing import Any

from . import Money
from ._agent_auth import sign_agent_request
from ._base58 import is_solana_address
from ._generated.agent_control.api.inspection import inspect_transaction
from ._generated.agent_control.models import DeclaredPayment, InspectTransaction
from .agent_budget import _UNITS, AgentCredential, _is_agent_control_endpoint, _u64

__all__ = ["AgentInspectionError", "inspect_agent_transaction"]

_CODE = re.compile(r"[a-z][a-z0-9_]{0,63}")
_BASE64 = re.compile(r"(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?")
_MAX_TRANSACTION_LENGTH = 1644
_INT32_MAX = (1 << 31) - 1
_ADDRESSES = ("payer", "source_token_account", "destination_token_account", "mint")
_INTENT_FIELDS = frozenset({*_ADDRESSES, "amount", "decimals"})
_ERRORS = {
    400: "Agent Control rejected the transaction or the declared payment as malformed.",
    401: "Agent Control rejected the agent credential.",
    404: "No policy is configured for this agent.",
    503: "Agent Control policy data is unavailable.",
}
_UNAVAILABLE = "Transaction inspection is unavailable."


class AgentInspectionError(Exception):
    """Error whose message is safe to show to a model or user."""


def _request(transaction: str, intent: Mapping[str, Any]) -> InspectTransaction:
    if (
        not isinstance(transaction, str)
        or not 0 < len(transaction) <= _MAX_TRANSACTION_LENGTH
        or not _BASE64.fullmatch(transaction)
    ):
        raise ValueError(f"transaction must be standard base64 of at most {_MAX_TRANSACTION_LENGTH} characters")
    if not isinstance(intent, Mapping) or set(intent) != _INTENT_FIELDS:
        raise ValueError("intent must hold exactly " + ", ".join(sorted(_INTENT_FIELDS)))
    for name in _ADDRESSES:
        if not is_solana_address(intent[name]):
            raise ValueError(f"intent {name} must be a Solana address")
    amount = Money(intent["amount"], intent["mint"]).amount
    decimals = intent["decimals"]
    if isinstance(decimals, bool) or not isinstance(decimals, int) or not 0 <= decimals <= 255:
        raise ValueError("intent decimals must be an integer from 0 to 255")
    return InspectTransaction(
        transaction=transaction,
        intent=DeclaredPayment(
            payer=intent["payer"],
            source_token_account=intent["source_token_account"],
            destination_token_account=intent["destination_token_account"],
            mint=intent["mint"],
            amount=str(amount),
            decimals=decimals,
        ),
    )


def _reason(entry: object) -> dict[str, Any] | None:
    if not isinstance(entry, dict) or not isinstance(entry.get("code"), str) or not _CODE.fullmatch(entry["code"]):
        return None
    reason: dict[str, Any] = {"code": entry["code"]}
    if "instruction" in entry:
        index = entry["instruction"]
        if isinstance(index, bool) or not isinstance(index, int) or not 0 <= index <= _INT32_MAX:
            return None
        reason["instruction"] = index
    if "program" in entry:
        if not is_solana_address(entry["program"]):
            return None
        reason["program"] = entry["program"]
    return reason


def _parse(data: object, credential: AgentCredential) -> dict[str, Any] | None:
    if not isinstance(data, dict):
        return None
    if (data.get("organization_id"), data.get("agent_id")) != (credential.organization_id, credential.agent_id):
        return None
    verdict, entries = data.get("verdict"), data.get("reasons")
    if not _u64(data.get("as_of_slot"), _UNITS) or verdict not in ("allow", "deny") or not isinstance(entries, list):
        return None
    if (verdict == "allow") != (not entries):
        return None
    reasons = []
    for entry in entries:
        reason = _reason(entry)
        if reason is None:
            return None
        reasons.append(reason)
    return {
        "organization_id": credential.organization_id,
        "agent_id": credential.agent_id,
        "verdict": verdict,
        "reasons": reasons,
        "as_of_slot": data["as_of_slot"],
    }


async def inspect_agent_transaction(
    credential: AgentCredential, transaction: str, intent: Mapping[str, Any]
) -> dict[str, Any]:
    """Check a base64 wire transaction against the declared payment and the agent's policy.

    ``intent`` holds payer, source_token_account, destination_token_account, mint, amount and
    decimals. The amount is integer base units of the mint, as an int or decimal string; floats are
    rejected. Read-only: nothing is signed on chain or sent. ``allow`` is a pre-check, not proof of
    on-chain enforcement.
    """
    body = _request(transaction, intent)
    content = json.dumps(body.to_dict(), separators=(",", ":")).encode("utf-8")
    client = credential.client
    path = f"/v1/organizations/{credential.organization_id}/agents/{credential.agent_id}/inspections"
    try:
        http = client.get_async_httpx_client()
        if not _is_agent_control_endpoint(http.base_url):
            raise AgentInspectionError(_UNAVAILABLE)
        prefix = http.base_url.raw_path.decode("ascii").rstrip("/")
        proof = sign_agent_request("POST", prefix + path, content, credential.sign_ed25519)
        kwargs = inspect_transaction._get_kwargs(
            credential.organization_id,
            credential.agent_id,
            body=body,
            x_tsix_timestamp=proof["X-TSIX-Timestamp"],
            x_tsix_nonce=proof["X-TSIX-Nonce"],
            x_tsix_signature=proof["X-TSIX-Signature"],
        )
        del kwargs["json"]
        response = await http.request(**kwargs, content=content, follow_redirects=False)
    except Exception:
        raise AgentInspectionError(_UNAVAILABLE) from None
    if response.status_code != 200:
        raise AgentInspectionError(_ERRORS.get(response.status_code, _UNAVAILABLE))
    try:
        inspection = _parse(json.loads(response.content), credential)
    except ValueError:
        inspection = None
    if inspection is None:
        raise AgentInspectionError(_UNAVAILABLE)
    return inspection
