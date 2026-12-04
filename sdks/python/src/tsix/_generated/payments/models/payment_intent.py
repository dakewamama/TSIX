from __future__ import annotations

import datetime
from collections.abc import Mapping
from typing import Any, TypeVar

from attrs import define as _attrs_define

from ..models.payment_intent_payment_mode import PaymentIntentPaymentMode
from ..models.solana_network import SolanaNetwork
from ..types import UNSET, Unset

T = TypeVar("T", bound="PaymentIntent")


@_attrs_define
class PaymentIntent:
    """
    Attributes:
        intent_id (str):
        revision (int):
        organization_id (str):
        amount (str): Unsigned 64-bit integer base units, represented as a decimal string.
        asset (str):
        network (SolanaNetwork):
        destination (str):
        expires_at (datetime.datetime):
        idempotency_key (str):
        payment_mode (PaymentIntentPaymentMode):
        purpose (str | Unset):
        agent_id (str | Unset):
    """

    intent_id: str
    revision: int
    organization_id: str
    amount: str
    asset: str
    network: SolanaNetwork
    destination: str
    expires_at: datetime.datetime
    idempotency_key: str
    payment_mode: PaymentIntentPaymentMode
    purpose: str | Unset = UNSET
    agent_id: str | Unset = UNSET

    def to_dict(self) -> dict[str, Any]:
        intent_id = self.intent_id

        revision = self.revision

        organization_id = self.organization_id

        amount = self.amount

        asset = self.asset

        network = self.network.value

        destination = self.destination

        expires_at = self.expires_at.isoformat()

        idempotency_key = self.idempotency_key

        payment_mode = self.payment_mode.value

        purpose = self.purpose

        agent_id = self.agent_id

        field_dict: dict[str, Any] = {}

        field_dict.update(
            {
                "intent_id": intent_id,
                "revision": revision,
                "organization_id": organization_id,
                "amount": amount,
                "asset": asset,
                "network": network,
                "destination": destination,
                "expires_at": expires_at,
                "idempotency_key": idempotency_key,
                "payment_mode": payment_mode,
            }
        )
        if purpose is not UNSET:
            field_dict["purpose"] = purpose
        if agent_id is not UNSET:
            field_dict["agent_id"] = agent_id

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        intent_id = d.pop("intent_id")

        revision = d.pop("revision")

        organization_id = d.pop("organization_id")

        amount = d.pop("amount")

        asset = d.pop("asset")

        network = SolanaNetwork(d.pop("network"))

        destination = d.pop("destination")

        expires_at = datetime.datetime.fromisoformat(d.pop("expires_at"))

        idempotency_key = d.pop("idempotency_key")

        payment_mode = PaymentIntentPaymentMode(d.pop("payment_mode"))

        purpose = d.pop("purpose", UNSET)

        agent_id = d.pop("agent_id", UNSET)

        payment_intent = cls(
            intent_id=intent_id,
            revision=revision,
            organization_id=organization_id,
            amount=amount,
            asset=asset,
            network=network,
            destination=destination,
            expires_at=expires_at,
            idempotency_key=idempotency_key,
            payment_mode=payment_mode,
            purpose=purpose,
            agent_id=agent_id,
        )

        return payment_intent
