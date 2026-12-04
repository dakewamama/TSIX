from __future__ import annotations

from collections.abc import Mapping
from typing import TYPE_CHECKING, Any, TypeVar

from attrs import define as _attrs_define

from ..models.payment_intent_response_status import PaymentIntentResponseStatus

if TYPE_CHECKING:
    from ..models.payment_intent import PaymentIntent


T = TypeVar("T", bound="PaymentIntentResponse")


@_attrs_define
class PaymentIntentResponse:
    """
    Attributes:
        intent (PaymentIntent):
        status (PaymentIntentResponseStatus):
    """

    intent: PaymentIntent
    status: PaymentIntentResponseStatus

    def to_dict(self) -> dict[str, Any]:
        intent = self.intent.to_dict()

        status = self.status.value

        field_dict: dict[str, Any] = {}

        field_dict.update(
            {
                "intent": intent,
                "status": status,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.payment_intent import PaymentIntent  # noqa: PLC0415

        d = dict(src_dict)
        intent = PaymentIntent.from_dict(d.pop("intent"))

        status = PaymentIntentResponseStatus(d.pop("status"))

        payment_intent_response = cls(
            intent=intent,
            status=status,
        )

        return payment_intent_response
