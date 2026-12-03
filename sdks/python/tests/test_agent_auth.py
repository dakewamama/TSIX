import hashlib

import pytest

from tsix import sign_agent_request


def test_signs_exact_bytes_and_returns_a_fresh_nonce() -> None:
    signed = []

    def signer(message: bytes) -> bytes:
        signed.append(message)
        return b"\0" * 63 + b"\x3a"

    body = b"\0\xff\r\n"
    target = "/v1/org/a%2Fb?tag=z&tag=a%20b"
    first = sign_agent_request("POST", target, body, signer)
    second = sign_agent_request("POST", target, body, signer)
    expected = [
        "tsix-agent-request-v1",
        "POST",
        target,
        hashlib.sha256(body).hexdigest(),
        first["X-TSIX-Timestamp"],
        first["X-TSIX-Nonce"],
    ]
    assert signed[0] == "\n".join(expected).encode("ascii")
    assert first["X-TSIX-Signature"] == "1" * 63 + "21"
    assert first["X-TSIX-Nonce"] != second["X-TSIX-Nonce"]


@pytest.mark.parametrize("target", ["/foo#fragment", "https://example.com/", "//example.com/", "/a b", "/a\n"])
def test_rejects_noncanonical_targets(target: str) -> None:
    with pytest.raises(ValueError, match="request target"):
        sign_agent_request("GET", target, b"", lambda _: b"\0" * 64)


def test_rejects_noncanonical_methods_and_invalid_signature_lengths() -> None:
    with pytest.raises(ValueError, match="method"):
        sign_agent_request("get", "/", b"", lambda _: b"\0" * 64)
    with pytest.raises(ValueError, match="signature"):
        sign_agent_request("GET", "/", b"", lambda _: b"short")
