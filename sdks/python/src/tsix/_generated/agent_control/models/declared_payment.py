from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar

from attrs import define as _attrs_define

T = TypeVar("T", bound="DeclaredPayment")


@_attrs_define
class DeclaredPayment:
    """The payment the agent declares. Every field must match the transaction exactly.

    Attributes:
        amount (str): Amount in integer base units of the mint.
        decimals (int): Decimals of the mint.
        destination_token_account (str): Token account the transfer credits.
        mint (str): Token mint of the transfer.
        payer (str): Fee payer. For a direct transfer, also its authority; for a Swig SignV2, the agent's bound Swig
            role authority.
        source_token_account (str): Token account the transfer debits. For a Swig SignV2, the Swig wallet's associated
            token account for the mint.
    """

    amount: str
    decimals: int
    destination_token_account: str
    mint: str
    payer: str
    source_token_account: str

    def to_dict(self) -> dict[str, Any]:
        amount = self.amount

        decimals = self.decimals

        destination_token_account = self.destination_token_account

        mint = self.mint

        payer = self.payer

        source_token_account = self.source_token_account

        field_dict: dict[str, Any] = {}

        field_dict.update(
            {
                "amount": amount,
                "decimals": decimals,
                "destination_token_account": destination_token_account,
                "mint": mint,
                "payer": payer,
                "source_token_account": source_token_account,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        amount = d.pop("amount")

        decimals = d.pop("decimals")

        destination_token_account = d.pop("destination_token_account")

        mint = d.pop("mint")

        payer = d.pop("payer")

        source_token_account = d.pop("source_token_account")

        declared_payment = cls(
            amount=amount,
            decimals=decimals,
            destination_token_account=destination_token_account,
            mint=mint,
            payer=payer,
            source_token_account=source_token_account,
        )

        return declared_payment
