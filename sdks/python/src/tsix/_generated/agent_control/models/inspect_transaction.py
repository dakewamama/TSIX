from __future__ import annotations

from collections.abc import Mapping
from typing import TYPE_CHECKING, Any, TypeVar

from attrs import define as _attrs_define

if TYPE_CHECKING:
    from ..models.declared_payment import DeclaredPayment


T = TypeVar("T", bound="InspectTransaction")


@_attrs_define
class InspectTransaction:
    """
    Attributes:
        intent (DeclaredPayment): The payment the agent declares. Every field must match the transaction exactly.
        transaction (str): Unsigned or signed wire transaction, legacy or version 0, in standard base64. Signatures are
            not checked.
    """

    intent: DeclaredPayment
    transaction: str

    def to_dict(self) -> dict[str, Any]:
        intent = self.intent.to_dict()

        transaction = self.transaction

        field_dict: dict[str, Any] = {}

        field_dict.update(
            {
                "intent": intent,
                "transaction": transaction,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.declared_payment import DeclaredPayment  # noqa: PLC0415

        d = dict(src_dict)
        intent = DeclaredPayment.from_dict(d.pop("intent"))

        transaction = d.pop("transaction")

        inspect_transaction = cls(
            intent=intent,
            transaction=transaction,
        )

        return inspect_transaction
