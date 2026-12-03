import assert from "node:assert/strict";
import { createHash, verify } from "node:crypto";
import { test } from "node:test";
import { signAgentRequest } from "../src/index.js";

function decodeSignature(encoded) {
  const alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
  const value = [...encoded].reduce((total, char) => {
    const digit = alphabet.indexOf(char);
    assert.ok(digit >= 0);
    return total * 58n + BigInt(digit);
  }, 0n);
  return Buffer.from(value.toString(16).padStart(128, "0"), "hex");
}

test("signs exact request bytes, replaces stale proof headers and disables redirects", async () => {
  const keys = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  const body = new Uint8Array([0, 255, 195, 169, 10]);
  const target = "/v1/orgs/a%2fb?filter=%20&tag=z&tag=a";
  const original = new Request("https://agent.example" + target + "#local", {
    method: "POST",
    headers: { Authorization: "Bearer fixture", "X-TSIX-Nonce": "old" },
    body,
  });
  const signed = await signAgentRequest(original, keys.privateKey);
  const nonce = signed.headers.get("X-TSIX-Nonce");
  const timestamp = signed.headers.get("X-TSIX-Timestamp");
  const signature = decodeSignature(signed.headers.get("X-TSIX-Signature"));
  assert.match(nonce, /^[A-Za-z0-9_-]{16,64}$/);
  assert.match(timestamp, /^\d+$/);
  assert.equal(signature.length, 64);
  assert.equal(signed.headers.get("Authorization"), "Bearer fixture");
  assert.equal(signed.redirect, "error");
  assert.equal(original.headers.get("X-TSIX-Nonce"), "old");
  assert.deepEqual(new Uint8Array(await signed.arrayBuffer()), body);
  const message = ["tsix-agent-request-v1", "POST", target, createHash("sha256").update(body).digest("hex"), timestamp, nonce].join("\n");
  assert.ok(verify(null, Buffer.from(message), keys.publicKey, signature));
  assert.ok(!verify(null, Buffer.from(message.replace("%20", "+")), keys.publicKey, signature));
  const retry = await signAgentRequest(original, keys.privateKey);
  assert.notEqual(retry.headers.get("X-TSIX-Nonce"), nonce);
  assert.deepEqual(new Uint8Array(await original.arrayBuffer()), body);
});

test("rejects non-HTTP URLs, noncanonical methods and non-Ed25519 keys", async () => {
  const keys = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  await assert.rejects(signAgentRequest(new Request("data:text/plain,hi"), keys.privateKey), /HTTP/);
  await assert.rejects(signAgentRequest(new Request("https://agent.example", { method: "propFind" }), keys.privateKey), /uppercase/);
  const hmac = await crypto.subtle.generateKey({ name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  await assert.rejects(signAgentRequest(new Request("https://agent.example"), hmac));
});
