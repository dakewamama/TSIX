"""TSIX Python SDK. Generated clients go in tsix/_generated (mise run gen)."""


def parse_base_units(value: str | int) -> int:
    """Parse a base-unit amount. Floats are rejected; amounts are integers."""
    if isinstance(value, bool) or isinstance(value, float):
        raise TypeError("amount must be an int or a decimal digit string")
    if isinstance(value, int):
        if value < 0:
            raise ValueError("amount must not be negative")
        return value
    if isinstance(value, str) and value.isdigit():
        return int(value)
    raise TypeError("amount must be an int or a decimal digit string")
