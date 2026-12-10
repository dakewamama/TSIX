import base64
import hmac

import pytest

from tsix import verify_webhook

KEY = bytes([17]) * 32
SECRET = "whsec_" + base64.b64encode(KEY).decode()
BODY = bytes([123, 0, 255, 10, 125])
DELIVERY_ID = "ce-test-finalized"
NOW = 1796300000


def proof(timestamp: int | str, delivery_id: str = DELIVERY_ID) -> dict[str, str]:
    payload = f"{delivery_id}.{timestamp}.".encode("ascii") + BODY
    signature = base64.b64encode(hmac.digest(KEY, payload, "sha256")).decode()
    return {
        "Webhook-Id": delivery_id,
        "Webhook-Timestamp": str(timestamp),
        "Webhook-Signature": f"v2a,unsupported v1,invalid v1,{signature}",
    }


@pytest.fixture(autouse=True)
def clock(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("tsix._webhook.time.time_ns", lambda: NOW * 1_000_000_000)


def test_verifies_exact_bytes_and_rejects_duplicate_proof_headers() -> None:
    headers = proof(NOW)
    assert verify_webhook(BODY, headers, SECRET)
    assert not verify_webhook(BODY[1:], headers, SECRET)
    assert not verify_webhook(BODY, {**headers, "webhook-id": DELIVERY_ID}, SECRET)
    headers["Webhook-Id"] += "-changed"
    assert not verify_webhook(BODY, headers, SECRET)


@pytest.mark.parametrize("timestamp", [NOW - 301, NOW + 301, f"0{NOW}", f"{NOW},{NOW}", "9" * 5000])
def test_rejects_invalid_timestamps(timestamp: int | str) -> None:
    assert not verify_webhook(BODY, proof(timestamp), SECRET)


def test_enforces_key_and_header_format() -> None:
    assert verify_webhook(BODY, proof(NOW + 300), SECRET)
    assert not verify_webhook(BODY, proof(NOW, "ambiguous.id"), SECRET)
    headers = proof(NOW)
    with pytest.raises(ValueError, match="signing secret"):
        verify_webhook(BODY, headers, "whsec_no")
    wrong = "whsec_" + base64.b64encode(bytes([18]) * 32).decode()
    assert not verify_webhook(BODY, headers, wrong)


def test_verifies_the_standard_webhooks_vector_that_payments_core_signs(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr("tsix._webhook.time.time_ns", lambda: 1614265330 * 1_000_000_000)
    headers = {
        "webhook-id": "msg_p5jXN8AQM9LWM0D4loKWxJek",
        "webhook-timestamp": "1614265330",
        "webhook-signature": "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=",
    }
    secret = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"
    assert verify_webhook(b'{"test": 2432232314}', headers, secret) is True
    assert verify_webhook(b'{"test": 2432232315}', headers, secret) is False
