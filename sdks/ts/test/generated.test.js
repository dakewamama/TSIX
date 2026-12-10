import assert from "node:assert/strict";
import { test } from "node:test";
import { getAgentIdentity } from "@tsix/sdk/agent-control";
import { createPaymentIntent, getHealth, getPaymentIntent } from "@tsix/sdk/payments";
import { signAgentRequest } from "../src/index.js";

test("generated Agent Control operation supports signed Fetch requests", async () => {
  const key = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  const identity = { organization_id: "org", agent_id: "agent", registration_grants_transfer: false };
  const result = await getAgentIdentity({
    baseUrl: "https://agents.example",
    path: { organization_id: "org", agent_id: "agent" },
    headers: { "X-TSIX-Timestamp": "", "X-TSIX-Nonce": "", "X-TSIX-Signature": "" },
    fetch: async (request) => {
      const signed = await signAgentRequest(request, key.privateKey);
      assert.equal(signed.url, "https://agents.example/v1/organizations/org/agents/agent");
      assert.equal(signed.method, "GET");
      assert.match(signed.headers.get("X-TSIX-Signature"), /^[1-9A-HJ-NP-Za-km-z]{64,88}$/);
      return Response.json(identity);
    },
  });
  assert.deepEqual(result.data, identity);
});

test("generated Payments operation uses its own origin and route", async () => {
  const result = await getHealth({
    baseUrl: "https://payments.example",
    fetch: async (request) => {
      assert.equal(request.url, "https://payments.example/healthz");
      assert.equal(request.method, "GET");
      return Response.json({ status: "ok" });
    },
  });
  assert.deepEqual(result.data, { status: "ok" });
});

test("generated payment intent operations preserve idempotency and amount", async () => {
  const baseUrl = "https://payments.example";
  const auth = "fixture-merchant";
  const body = {
    amount: "9007199254740993",
    asset: "So11111111111111111111111111111111111111112",
    network: "solana-devnet",
    destination: "11111111111111111111111111111111",
    expires_at: "2030-01-01T00:00:00Z",
  };
  const unavailable = { code: "payment_intents_unavailable", message: "Unavailable" };
  const created = await createPaymentIntent({
    baseUrl,
    auth,
    headers: { "idempotency-key": "request-1" },
    body,
    fetch: async (request) => {
      assert.equal(request.url, baseUrl + "/v1/payment_intents");
      assert.equal(request.method, "POST");
      assert.equal(request.headers.get("Authorization"), "Bearer " + auth);
      assert.equal(request.headers.get("Idempotency-Key"), "request-1");
      assert.deepEqual(await request.json(), body);
      return Response.json(unavailable, { status: 501 });
    },
  });
  const read = await getPaymentIntent({
    baseUrl,
    auth,
    path: { intent_id: "pi_fixture" },
    fetch: async (request) => {
      assert.equal(request.url, baseUrl + "/v1/payment_intents/pi_fixture");
      assert.equal(request.headers.get("Authorization"), "Bearer " + auth);
      return Response.json(unavailable, { status: 501 });
    },
  });
  assert.deepEqual(created.error, unavailable);
  assert.deepEqual(read.error, unavailable);
});

test("payment SDK creates a key by default and accepts it on retry", async () => {
  const seen = [];
  const options = {
    baseUrl: "https://payments.example",
    auth: "fixture-merchant",
    body: {
      amount: "42",
      asset: "So11111111111111111111111111111111111111112",
      network: "solana-devnet",
      destination: "11111111111111111111111111111111",
    },
    fetch: async (request) => {
      seen.push({ key: request.headers.get("Idempotency-Key"), body: await request.text() });
      return Response.json({ code: "payment_intents_unavailable", message: "Unavailable" }, { status: 501 });
    },
  };
  await createPaymentIntent(options);
  await createPaymentIntent({ ...options, headers: { "Idempotency-Key": seen[0].key } });
  await createPaymentIntent(options);
  assert.match(seen[0].key, /^[0-9a-f-]{36}$/);
  assert.deepEqual(seen[1], seen[0]);
  assert.notEqual(seen[2].key, seen[0].key);
});

test("payment SDK refuses conflicting idempotency headers before sending", async () => {
  await assert.rejects(async () => createPaymentIntent({
    baseUrl: "https://payments.example",
    auth: "fixture-merchant",
    body: {
      amount: "42",
      asset: "So11111111111111111111111111111111111111112",
      network: "solana-devnet",
      destination: "11111111111111111111111111111111",
    },
    headers: { "Idempotency-Key": "original", "idempotency-key": "different" },
    fetch: async () => assert.fail("ambiguous payment must not be sent"),
  }), /multiple Idempotency-Key headers/);
});
