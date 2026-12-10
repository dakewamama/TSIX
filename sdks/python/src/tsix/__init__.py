"""TSIX Python SDK. Generated clients go in tsix/_generated (mise run gen)."""

from dataclasses import dataclass

from ._agent_auth import sign_agent_request
from ._base58 import is_solana_address
from ._webhook import verify_webhook

__all__ = ["Money", "parse_base_units", "sign_agent_request", "verify_webhook"]


def parse_base_units(value: str | int) -> int:
    """Parse a base-unit amount. Floats are rejected; amounts are integers."""
    if isinstance(value, bool) or isinstance(value, float):
        raise TypeError("amount must be an int or a decimal digit string")
    if isinstance(value, int):
        if value < 0:
            raise ValueError("amount must not be negative")
        return value
    if isinstance(value, str) and value.isascii() and value.isdigit():
        return int(value)
    raise TypeError("amount must be an int or a decimal digit string")


@dataclass(frozen=True, slots=True, init=False)
class Money:
    """Solana token amount in unsigned 64-bit base units."""

    amount: int
    mint: str

    def __init__(self, amount: str | int, mint: str) -> None:
        units = parse_base_units(amount)
        if units > (1 << 64) - 1:
            raise ValueError("amount exceeds u64")
        if not is_solana_address(mint):
            raise ValueError("mint must be a Solana address")
        object.__setattr__(self, "amount", units)
        object.__setattr__(self, "mint", mint)

    def to_json(self) -> dict[str, str]:
        """Return the amount as a decimal string with its mint."""
        return {"amount": str(self.amount), "mint": self.mint}
