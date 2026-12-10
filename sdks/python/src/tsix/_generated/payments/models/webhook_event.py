from __future__ import annotations

import datetime
from collections.abc import Mapping
from typing import TYPE_CHECKING, Any, TypeVar

from attrs import define as _attrs_define

if TYPE_CHECKING:
    from ..models.webhook_event_data import WebhookEventData


T = TypeVar("T", bound="WebhookEvent")


@_attrs_define
class WebhookEvent:
    """Body of every webhook delivery. Headers webhook-id, webhook-timestamp and webhook-signature follow Standard Webhooks
    v1 (HMAC-SHA256 over "id.timestamp.body"). Events of one aggregate arrive in commit order.

        Attributes:
            type_ (str): Event type, for example payment_intent.created.
            timestamp (datetime.datetime): When the event committed.
            data (WebhookEventData): The event record, for example the PaymentIntent event in contracts/events/payment-
                intent.schema.json. Amounts are base-unit decimal strings.
    """

    type_: str
    timestamp: datetime.datetime
    data: WebhookEventData

    def to_dict(self) -> dict[str, Any]:
        type_ = self.type_

        timestamp = self.timestamp.isoformat()

        data = self.data.to_dict()

        field_dict: dict[str, Any] = {}

        field_dict.update(
            {
                "type": type_,
                "timestamp": timestamp,
                "data": data,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.webhook_event_data import WebhookEventData  # noqa: PLC0415

        d = dict(src_dict)
        type_ = d.pop("type")

        timestamp = datetime.datetime.fromisoformat(d.pop("timestamp"))

        data = WebhookEventData.from_dict(d.pop("data"))

        webhook_event = cls(
            type_=type_,
            timestamp=timestamp,
            data=data,
        )

        return webhook_event
