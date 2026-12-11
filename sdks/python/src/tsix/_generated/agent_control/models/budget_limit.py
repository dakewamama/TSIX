from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, cast

from attrs import define as _attrs_define
from attrs import field as _attrs_field

T = TypeVar("T", bound="BudgetLimit")


@_attrs_define
class BudgetLimit:
    """
    Attributes:
        limit (str): Limit for one window in integer base units of the mint, capped by every parent in the delegation
            chain.
        mint (str): Token mint the limit applies to.
        remaining (str): Amount left in the current window in integer base units of the mint. Zero when the role or an
            ancestor is revoked.
        settled (str): Amount already settled in the current window in integer base units of the mint. Stays visible
            after revocation.
        unresolved (str): Amount reserved by executions that have not settled in integer base units of the mint. Stays
            visible after revocation.
        window_slots (None | str): Window length in slots, or null for a limit that never resets.
    """

    limit: str
    mint: str
    remaining: str
    settled: str
    unresolved: str
    window_slots: None | str
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> dict[str, Any]:
        limit = self.limit

        mint = self.mint

        remaining = self.remaining

        settled = self.settled

        unresolved = self.unresolved

        window_slots: None | str
        window_slots = self.window_slots

        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "limit": limit,
                "mint": mint,
                "remaining": remaining,
                "settled": settled,
                "unresolved": unresolved,
                "window_slots": window_slots,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        limit = d.pop("limit")

        mint = d.pop("mint")

        remaining = d.pop("remaining")

        settled = d.pop("settled")

        unresolved = d.pop("unresolved")

        def _parse_window_slots(data: object) -> None | str:
            if data is None:
                return data
            return cast(None | str, data)

        window_slots = _parse_window_slots(d.pop("window_slots"))

        budget_limit = cls(
            limit=limit,
            mint=mint,
            remaining=remaining,
            settled=settled,
            unresolved=unresolved,
            window_slots=window_slots,
        )

        budget_limit.additional_properties = d
        return budget_limit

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
