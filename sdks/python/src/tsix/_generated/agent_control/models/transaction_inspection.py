from __future__ import annotations

from collections.abc import Mapping
from typing import TYPE_CHECKING, Any, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..models.transaction_inspection_verdict import TransactionInspectionVerdict

if TYPE_CHECKING:
    from ..models.inspection_denial import InspectionDenial


T = TypeVar("T", bound="TransactionInspection")


@_attrs_define
class TransactionInspection:
    """
    Attributes:
        agent_id (str):
        as_of_slot (str): Slot of the policy snapshot the transaction was checked against. On-chain state stays
            authoritative.
        organization_id (str):
        reasons (list[InspectionDenial]): Why the transaction is denied. Empty when it is allowed.
        verdict (TransactionInspectionVerdict):
    """

    agent_id: str
    as_of_slot: str
    organization_id: str
    reasons: list[InspectionDenial]
    verdict: TransactionInspectionVerdict
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> dict[str, Any]:
        agent_id = self.agent_id

        as_of_slot = self.as_of_slot

        organization_id = self.organization_id

        reasons = []
        for reasons_item_data in self.reasons:
            reasons_item = reasons_item_data.to_dict()
            reasons.append(reasons_item)

        verdict = self.verdict.value

        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "agent_id": agent_id,
                "as_of_slot": as_of_slot,
                "organization_id": organization_id,
                "reasons": reasons,
                "verdict": verdict,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.inspection_denial import InspectionDenial  # noqa: PLC0415

        d = dict(src_dict)
        agent_id = d.pop("agent_id")

        as_of_slot = d.pop("as_of_slot")

        organization_id = d.pop("organization_id")

        reasons = []
        _reasons = d.pop("reasons")
        for reasons_item_data in _reasons:
            reasons_item = InspectionDenial.from_dict(reasons_item_data)

            reasons.append(reasons_item)

        verdict = TransactionInspectionVerdict(d.pop("verdict"))

        transaction_inspection = cls(
            agent_id=agent_id,
            as_of_slot=as_of_slot,
            organization_id=organization_id,
            reasons=reasons,
            verdict=verdict,
        )

        transaction_inspection.additional_properties = d
        return transaction_inspection

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
