from __future__ import annotations

import datetime
from collections.abc import Mapping
from typing import Any, TypeVar

from attrs import define as _attrs_define

from ..models.solana_network import SolanaNetwork
from ..types import UNSET, Unset

T = TypeVar("T", bound="CreatePaymentIntent")


@_attrs_define
class CreatePaymentIntent:
    """
    Attributes:
        amount (str): Unsigned 64-bit integer base units, represented as a decimal string.
        asset (str):
        network (SolanaNetwork):
        destination (str):
        expires_at (datetime.datetime):
        purpose (str | Unset):
    """

    amount: str
    asset: str
    network: SolanaNetwork
    destination: str
    expires_at: datetime.datetime
    purpose: str | Unset = UNSET

    def to_dict(self) -> dict[str, Any]:
        amount = self.amount

        asset = self.asset

        network = self.network.value

        destination = self.destination

        expires_at = self.expires_at.isoformat()

        purpose = self.purpose

        field_dict: dict[str, Any] = {}

        field_dict.update(
            {
                "amount": amount,
                "asset": asset,
                "network": network,
                "destination": destination,
                "expires_at": expires_at,
            }
        )
        if purpose is not UNSET:
            field_dict["purpose"] = purpose

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        amount = d.pop("amount")

        asset = d.pop("asset")

        network = SolanaNetwork(d.pop("network"))

        destination = d.pop("destination")

        expires_at = datetime.datetime.fromisoformat(d.pop("expires_at"))

        purpose = d.pop("purpose", UNSET)

        create_payment_intent = cls(
            amount=amount,
            asset=asset,
            network=network,
            destination=destination,
            expires_at=expires_at,
            purpose=purpose,
        )

        return create_payment_intent
