import pytest

from tsix import Money, parse_base_units


def test_accepts_ints_and_digit_strings() -> None:
    assert parse_base_units("30") == 30
    assert parse_base_units(30) == 30


def test_rejects_floats_and_decimals() -> None:
    with pytest.raises(TypeError):
        parse_base_units(30.0)
    with pytest.raises(TypeError):
        parse_base_units("30.5")


@pytest.mark.parametrize("amount", ["١٢٣", "²", ""])
def test_rejects_non_ascii_digit_strings(amount: str) -> None:
    with pytest.raises(TypeError):
        parse_base_units(amount)


MINT = "So11111111111111111111111111111111111111112"


def test_money_preserves_u64_and_mint() -> None:
    money = Money("18446744073709551615", MINT)
    assert money.amount == 2**64 - 1
    assert money.to_json() == {"amount": "18446744073709551615", "mint": MINT}
    with pytest.raises(AttributeError):
        money.mint = "other"


@pytest.mark.parametrize("amount", [True, 1.5, -1, 2**64])
def test_money_rejects_invalid_amounts(amount: object) -> None:
    with pytest.raises((ValueError, TypeError)):
        Money(amount, MINT)


@pytest.mark.parametrize("mint", ["USDC", "1" * 33, "z" * 44, MINT.replace("S", "0")])
def test_money_rejects_invalid_mints(mint: str) -> None:
    with pytest.raises(ValueError):
        Money(1, mint)
