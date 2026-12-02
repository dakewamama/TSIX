import pytest

from tsix import parse_base_units


def test_accepts_ints_and_digit_strings() -> None:
    assert parse_base_units("30") == 30
    assert parse_base_units(30) == 30


def test_rejects_floats_and_decimals() -> None:
    with pytest.raises(TypeError):
        parse_base_units(30.0)
    with pytest.raises(TypeError):
        parse_base_units("30.5")
