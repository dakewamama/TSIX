import assert from "node:assert/strict";
import { createHmac } from "node:crypto";
import { test } from "node:test";
import { verifyWebhook } from "../src/index.js";

const key = Buffer.alloc(32, 17);
const secret = "whsec_" + key.toString("base64");
const body = Buffer.from([123, 0, 255, 10, 125]);
const id = "ce-test-finalized";

function fixture(timestamp, messageId = id) {
  const signature = createHmac("sha256", key).update(`${messageId}.${timestamp}.`).update(body).digest("base64");
  return new Headers({
    "Webhook-Id": messageId,
    "Webhook-Timestamp": String(timestamp),
    "Webhook-Signature": "v2a,unsupported v1,invalid v1," + signature,
  });
}

test("verifies the exact raw payload using a matching v1 signature", async () => {
  const headers = fixture(Math.floor(Date.now() / 1000));
  assert.equal(await verifyWebhook(body, headers, secret), true);
  assert.equal(await verifyWebhook(body.subarray(1), headers, secret), false);
  headers.set("Webhook-Id", id + "-different");
  assert.equal(await verifyWebhook(body, headers, secret), false);
});

test("rejects stale or future deliveries and ambiguous headers", async ({ mock }) => {
  mock.method(Date, "now", () => 1796300000_000);
  const now = Math.floor(Date.now() / 1000);
  for (const timestamp of [now - 301, now + 301, "0" + now, now + "," + now]) {
    assert.equal(await verifyWebhook(body, fixture(timestamp), secret), false);
  }
  assert.equal(await verifyWebhook(body, fixture(now, "ambiguous.id"), secret), false);
  const headers = fixture(now);
  headers.delete("Webhook-Signature");
  assert.equal(await verifyWebhook(body, headers, secret), false);
});

test("verifies the Standard Webhooks vector that Payments Core signs", async ({ mock }) => {
  // Same literals as services/payments-core/internal/webhooks/signature_test.go.
  mock.method(Date, "now", () => 1614265330_000);
  const vector = new Headers({
    "webhook-id": "msg_p5jXN8AQM9LWM0D4loKWxJek",
    "webhook-timestamp": "1614265330",
    "webhook-signature": "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=",
  });
  const payload = new TextEncoder().encode('{"test": 2432232314}');
  assert.equal(await verifyWebhook(payload, vector, "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"), true);
  assert.equal(await verifyWebhook(payload.subarray(1), vector, "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"), false);
});

test("rejects malformed and incorrect secrets", async () => {
  const headers = fixture(Math.floor(Date.now() / 1000));
  await assert.rejects(verifyWebhook(body, headers, "whsec_aab="), /invalid TSIX/);
  await assert.rejects(verifyWebhook(body, headers, key.toString("base64")), /invalid TSIX/);
  assert.equal(await verifyWebhook(body, headers, "whsec_" + Buffer.alloc(32, 18).toString("base64")), false);
});
