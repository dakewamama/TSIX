import hashlib
import re
import time
import uuid
from collections.abc import Callable

from ._base58 import encode_base58

_METHOD = re.compile(r"[!#$%&'*+.^_`|~0-9A-Z-]+")
_TARGET = re.compile(r"/[!-~]*")


def sign_agent_request(
    method: str,
    target: str,
    body: bytes,
    sign_ed25519: Callable[[bytes], bytes],
) -> dict[str, str]:
    """Return proof headers for the exact method, path, query and raw body."""
    if not _METHOD.fullmatch(method):
        raise ValueError("request method must be an uppercase HTTP token")
    if not _TARGET.fullmatch(target) or "#" in target or target.startswith("//"):
        raise ValueError("request target must be a percent-encoded path and query")
    if not isinstance(body, bytes):
        raise TypeError("request body must be bytes")

    digest = hashlib.sha256(body).hexdigest()
    timestamp = str(time.time_ns() // 1_000_000_000)
    nonce = str(uuid.uuid4())
    message = "\n".join(("tsix-agent-request-v1", method, target, digest, timestamp, nonce))
    signature = sign_ed25519(message.encode("ascii"))
    if not isinstance(signature, bytes) or len(signature) != 64:
        raise ValueError("Ed25519 signer must return 64 signature bytes")
    return {
        "X-TSIX-Timestamp": timestamp,
        "X-TSIX-Nonce": nonce,
        "X-TSIX-Signature": encode_base58(signature),
    }
