_ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"


def is_solana_address(address: str) -> bool:
    if not isinstance(address, str) or not 32 <= len(address) <= 44:
        return False
    significant = address.lstrip("1")
    value = 0
    for char in significant:
        digit = _ALPHABET.find(char)
        if digit < 0:
            return False
        value = value * 58 + digit
    return len(address) - len(significant) + (value.bit_length() + 7) // 8 == 32


def encode_base58(data: bytes) -> str:
    value = int.from_bytes(data, "big")
    digits = []
    while value:
        value, digit = divmod(value, 58)
        digits.append(_ALPHABET[digit])
    return "1" * (len(data) - len(data.lstrip(b"\0"))) + "".join(reversed(digits))
