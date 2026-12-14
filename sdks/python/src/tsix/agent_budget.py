"""Signed reads of an agent's budget from Agent Control."""

import json
import re
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

import httpx

from ._agent_auth import sign_agent_request
from ._base58 import is_solana_address
from ._generated.agent_control import Client
from ._generated.agent_control.api.budget import get_agent_budget

__all__ = ["AgentBudgetError", "AgentCredential", "read_agent_budget"]

_ID = re.compile(r"[a-z0-9][a-z0-9_-]{0,63}")
_UNITS = re.compile(r"0|[1-9][0-9]{0,19}")
_SLOTS = re.compile(r"[1-9][0-9]{0,19}")
_U64_MAX = (1 << 64) - 1
_ERRORS = {
    401: "Agent Control rejected the agent credential.",
    404: "No budget is configured for this agent.",
    503: "Agent Control budget data is unavailable.",
}
_UNAVAILABLE = "Agent budget is unavailable."
_LOOPBACK = frozenset({"127.0.0.1", "::1"})


class AgentBudgetError(Exception):
    """Error whose message is safe to show to a model or user."""


@dataclass(frozen=True, slots=True)
class AgentCredential:
    """An Agent Control client plus the agent's Ed25519 request signer. The signer cannot move funds."""

    client: Client
    organization_id: str
    agent_id: str
    sign_ed25519: Callable[[bytes], bytes]

    def __post_init__(self) -> None:
        if not isinstance(self.client, Client):
            raise TypeError("client must be an Agent Control Client")
        try:
            base_url = httpx.URL(self.client._base_url)
        except (TypeError, httpx.InvalidURL):
            base_url = None
        if base_url is None or not _is_agent_control_endpoint(base_url):
            raise ValueError("client base_url must be an HTTPS or loopback HTTP Agent Control endpoint")
        if not (_ID.fullmatch(self.organization_id) and _ID.fullmatch(self.agent_id)):
            raise ValueError("organization_id and agent_id must be Agent Control IDs")
        if not callable(self.sign_ed25519):
            raise TypeError("sign_ed25519 must be callable")


def _is_agent_control_endpoint(url: httpx.URL) -> bool:
    if url.userinfo or url.query or url.fragment or not url.host:
        return False
    return url.scheme == "https" or (url.scheme == "http" and url.host in _LOOPBACK)


def _u64(value: object, pattern: re.Pattern[str]) -> bool:
    return isinstance(value, str) and bool(pattern.fullmatch(value)) and int(value) <= _U64_MAX


def _parse(data: object, credential: AgentCredential) -> dict[str, Any] | None:
    if not isinstance(data, dict):
        return None
    if (data.get("organization_id"), data.get("agent_id")) != (credential.organization_id, credential.agent_id):
        return None
    limits = data.get("limits")
    if not _u64(data.get("as_of_slot"), _UNITS) or not isinstance(limits, list):
        return None
    parsed = []
    for entry in limits:
        if not isinstance(entry, dict) or not is_solana_address(entry.get("mint")):
            return None
        limit, remaining = entry.get("limit"), entry.get("remaining")
        settled, unresolved, window = entry.get("settled"), entry.get("unresolved"), entry.get("window_slots")
        if not (
            _u64(limit, _UNITS)
            and _u64(remaining, _UNITS)
            and _u64(settled, _UNITS)
            and _u64(unresolved, _UNITS)
        ) or int(remaining) > int(limit):
            return None
        if window is not None and not _u64(window, _SLOTS):
            return None
        parsed.append(
            {
                "mint": entry["mint"],
                "limit": limit,
                "remaining": remaining,
                "settled": settled,
                "unresolved": unresolved,
                "window_slots": window,
            }
        )
    return {
        "organization_id": credential.organization_id,
        "agent_id": credential.agent_id,
        "as_of_slot": data["as_of_slot"],
        "limits": parsed,
    }


async def read_agent_budget(credential: AgentCredential) -> dict[str, Any]:
    """Read the agent's limits per mint. Amounts and slots are decimal strings."""
    client = credential.client
    path = f"/v1/organizations/{credential.organization_id}/agents/{credential.agent_id}/budget"
    try:
        http = client.get_async_httpx_client()
        if not _is_agent_control_endpoint(http.base_url):
            raise AgentBudgetError(_UNAVAILABLE)
        prefix = http.base_url.raw_path.decode("ascii").rstrip("/")
        proof = sign_agent_request("GET", prefix + path, b"", credential.sign_ed25519)
        kwargs = get_agent_budget._get_kwargs(
            credential.organization_id,
            credential.agent_id,
            x_tsix_timestamp=proof["X-TSIX-Timestamp"],
            x_tsix_nonce=proof["X-TSIX-Nonce"],
            x_tsix_signature=proof["X-TSIX-Signature"],
        )
        response = await http.request(**kwargs, follow_redirects=False)
    except Exception:
        raise AgentBudgetError(_UNAVAILABLE) from None
    if response.status_code != 200:
        raise AgentBudgetError(_ERRORS.get(response.status_code, _UNAVAILABLE))
    try:
        budget = _parse(json.loads(response.content), credential)
    except ValueError:
        budget = None
    if budget is None:
        raise AgentBudgetError(_UNAVAILABLE)
    return budget
