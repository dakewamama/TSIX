from __future__ import annotations

import datetime
from collections.abc import Mapping
from typing import Any, TypeVar

from attrs import define as _attrs_define

from ..models.webhook_delivery_status import WebhookDeliveryStatus
from ..types import UNSET, Unset

T = TypeVar("T", bound="WebhookDelivery")


@_attrs_define
class WebhookDelivery:
    """
    Attributes:
        delivery_id (str): Delivery identifier as a decimal string.
        message_id (str): The webhook-id header. A replay keeps the original value.
        event_type (str):
        aggregate_type (str):
        aggregate_id (str):
        sequence (int): Position of the event among the events of its aggregate.
        status (WebhookDeliveryStatus): failed means every attempt was used or the endpoint was disabled.
        attempts (int):
        created_at (datetime.datetime):
        replay_of (str | Unset): Delivery identifier as a decimal string.
        last_attempt_at (datetime.datetime | Unset):
        last_response_status (int | Unset):
        completed_at (datetime.datetime | Unset):
    """

    delivery_id: str
    message_id: str
    event_type: str
    aggregate_type: str
    aggregate_id: str
    sequence: int
    status: WebhookDeliveryStatus
    attempts: int
    created_at: datetime.datetime
    replay_of: str | Unset = UNSET
    last_attempt_at: datetime.datetime | Unset = UNSET
    last_response_status: int | Unset = UNSET
    completed_at: datetime.datetime | Unset = UNSET

    def to_dict(self) -> dict[str, Any]:
        delivery_id = self.delivery_id

        message_id = self.message_id

        event_type = self.event_type

        aggregate_type = self.aggregate_type

        aggregate_id = self.aggregate_id

        sequence = self.sequence

        status = self.status.value

        attempts = self.attempts

        created_at = self.created_at.isoformat()

        replay_of = self.replay_of

        last_attempt_at: str | Unset = UNSET
        if not isinstance(self.last_attempt_at, Unset):
            last_attempt_at = self.last_attempt_at.isoformat()

        last_response_status = self.last_response_status

        completed_at: str | Unset = UNSET
        if not isinstance(self.completed_at, Unset):
            completed_at = self.completed_at.isoformat()

        field_dict: dict[str, Any] = {}

        field_dict.update(
            {
                "delivery_id": delivery_id,
                "message_id": message_id,
                "event_type": event_type,
                "aggregate_type": aggregate_type,
                "aggregate_id": aggregate_id,
                "sequence": sequence,
                "status": status,
                "attempts": attempts,
                "created_at": created_at,
            }
        )
        if replay_of is not UNSET:
            field_dict["replay_of"] = replay_of
        if last_attempt_at is not UNSET:
            field_dict["last_attempt_at"] = last_attempt_at
        if last_response_status is not UNSET:
            field_dict["last_response_status"] = last_response_status
        if completed_at is not UNSET:
            field_dict["completed_at"] = completed_at

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        delivery_id = d.pop("delivery_id")

        message_id = d.pop("message_id")

        event_type = d.pop("event_type")

        aggregate_type = d.pop("aggregate_type")

        aggregate_id = d.pop("aggregate_id")

        sequence = d.pop("sequence")

        status = WebhookDeliveryStatus(d.pop("status"))

        attempts = d.pop("attempts")

        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))

        replay_of = d.pop("replay_of", UNSET)

        _last_attempt_at = d.pop("last_attempt_at", UNSET)
        last_attempt_at: datetime.datetime | Unset
        if isinstance(_last_attempt_at, Unset):
            last_attempt_at = UNSET
        else:
            last_attempt_at = datetime.datetime.fromisoformat(_last_attempt_at)

        last_response_status = d.pop("last_response_status", UNSET)

        _completed_at = d.pop("completed_at", UNSET)
        completed_at: datetime.datetime | Unset
        if isinstance(_completed_at, Unset):
            completed_at = UNSET
        else:
            completed_at = datetime.datetime.fromisoformat(_completed_at)

        webhook_delivery = cls(
            delivery_id=delivery_id,
            message_id=message_id,
            event_type=event_type,
            aggregate_type=aggregate_type,
            aggregate_id=aggregate_id,
            sequence=sequence,
            status=status,
            attempts=attempts,
            created_at=created_at,
            replay_of=replay_of,
            last_attempt_at=last_attempt_at,
            last_response_status=last_response_status,
            completed_at=completed_at,
        )

        return webhook_delivery
