from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar

from attrs import define as _attrs_define

T = TypeVar("T", bound="RegisterAgent")


@_attrs_define
class RegisterAgent:
    """
    Attributes:
        request_key (str):
        wallet (str):
    """

    request_key: str
    wallet: str

    def to_dict(self) -> dict[str, Any]:
        request_key = self.request_key

        wallet = self.wallet

        field_dict: dict[str, Any] = {}

        field_dict.update(
            {
                "request_key": request_key,
                "wallet": wallet,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        request_key = d.pop("request_key")

        wallet = d.pop("wallet")

        register_agent = cls(
            request_key=request_key,
            wallet=wallet,
        )

        return register_agent
