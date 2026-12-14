from __future__ import annotations

from collections.abc import Mapping
from typing import TYPE_CHECKING, Any, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

if TYPE_CHECKING:
    from ..models.budget_limit import BudgetLimit


T = TypeVar("T", bound="AgentBudget")


@_attrs_define
class AgentBudget:
    """
    Attributes:
        agent_id (str):
        as_of_slot (str): Slot at which these figures were observed. On-chain state stays authoritative.
        limits (list[BudgetLimit]):
        organization_id (str):
    """

    agent_id: str
    as_of_slot: str
    limits: list[BudgetLimit]
    organization_id: str
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> dict[str, Any]:
        agent_id = self.agent_id

        as_of_slot = self.as_of_slot

        limits = []
        for limits_item_data in self.limits:
            limits_item = limits_item_data.to_dict()
            limits.append(limits_item)

        organization_id = self.organization_id

        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "agent_id": agent_id,
                "as_of_slot": as_of_slot,
                "limits": limits,
                "organization_id": organization_id,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.budget_limit import BudgetLimit  # noqa: PLC0415

        d = dict(src_dict)
        agent_id = d.pop("agent_id")

        as_of_slot = d.pop("as_of_slot")

        limits = []
        _limits = d.pop("limits")
        for limits_item_data in _limits:
            limits_item = BudgetLimit.from_dict(limits_item_data)

            limits.append(limits_item)

        organization_id = d.pop("organization_id")

        agent_budget = cls(
            agent_id=agent_id,
            as_of_slot=as_of_slot,
            limits=limits,
            organization_id=organization_id,
        )

        agent_budget.additional_properties = d
        return agent_budget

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
