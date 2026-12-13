from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..models.inspection_denial_code import InspectionDenialCode
from ..types import UNSET, Unset

T = TypeVar("T", bound="InspectionDenial")


@_attrs_define
class InspectionDenial:
    """
    Attributes:
        code (InspectionDenialCode):
        instruction (int | Unset): Index of the instruction that caused the denial, when one did.
        program (str | Unset): Program the instruction invokes, for `unknown_program`, or the program a Swig SignV2
            wraps, for `unknown_inner_program`.
        simulation_error (str | Unset): For `simulation_failed`: the runtime error name in snake case, or
            `custom_<code>` for a program's custom error. Simulation logs are never returned.
    """

    code: InspectionDenialCode
    instruction: int | Unset = UNSET
    program: str | Unset = UNSET
    simulation_error: str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> dict[str, Any]:
        code = self.code.value

        instruction = self.instruction

        program = self.program

        simulation_error = self.simulation_error

        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "code": code,
            }
        )
        if instruction is not UNSET:
            field_dict["instruction"] = instruction
        if program is not UNSET:
            field_dict["program"] = program
        if simulation_error is not UNSET:
            field_dict["simulation_error"] = simulation_error

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        code = InspectionDenialCode(d.pop("code"))

        instruction = d.pop("instruction", UNSET)

        program = d.pop("program", UNSET)

        simulation_error = d.pop("simulation_error", UNSET)

        inspection_denial = cls(
            code=code,
            instruction=instruction,
            program=program,
            simulation_error=simulation_error,
        )

        inspection_denial.additional_properties = d
        return inspection_denial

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
