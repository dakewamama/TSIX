import base64
import binascii
import hmac
import re
import time
from collections.abc import Mapping

_PROOF_HEADERS = {"webhook-id", "webhook-timestamp", "webhook-signature"}
_ID = re.compile(r"[!-~]+")
_TIMESTAMP = re.compile(r"[1-9][0-9]{0,15}")
_TOLERANCE_SECONDS = 300


def _decode_base64(value: str) -> bytes | None:
    try:
        decoded = base64.b64decode(value, validate=True)
    except (binascii.Error, ValueError):
        return None
    return decoded if base64.b64encode(decoded).decode("ascii") == value else None


def verify_webhook(body: bytes, headers: Mapping[str, str], secret: str) -> bool:
    """Verify the timestamp and Standard Webhooks v1 HMAC on a raw TSIX delivery."""
    material = _decode_base64(secret[6:]) if isinstance(secret, str) and secret.startswith("whsec_") else None
    if material is None or len(material) < 24:
        raise ValueError("invalid TSIX webhook signing secret")
    if not isinstance(body, bytes):
        raise TypeError("webhook body must be bytes")

    proof = {}
    for name, value in headers.items():
        name = name.lower()
        if name not in _PROOF_HEADERS:
            continue
        if name in proof:
            return False
        proof[name] = value

    delivery_id = proof.get("webhook-id", "")
    timestamp = proof.get("webhook-timestamp", "")
    if not _ID.fullmatch(delivery_id) or any(char in delivery_id for char in ".,"):
        return False
    if not _TIMESTAMP.fullmatch(timestamp):
        return False
    if abs(time.time_ns() // 1_000_000_000 - int(timestamp)) > _TOLERANCE_SECONDS:
        return False

    signed = f"{delivery_id}.{timestamp}.".encode("ascii") + body
    expected = hmac.digest(material, signed, "sha256")
    for entry in proof.get("webhook-signature", "").split(" "):
        if entry.startswith("v1,"):
            signature = _decode_base64(entry[3:])
            if signature is not None and hmac.compare_digest(signature, expected):
                return True
    return False
