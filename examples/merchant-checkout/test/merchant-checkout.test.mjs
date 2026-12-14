import test from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { createHmac, randomBytes, randomUUID } from "node:crypto";
import { createMerchantServer, DEVNET_USDC_MINT } from "../server.mjs";
import {
  createCheckoutSession,
  renderCheckoutMarkup,
  pollOrderStatus,
} from "../checkout-plugin.mjs";

const TEST_API_KEY = "tsix_test_secret_merchant_key_do_not_leak";
const TEST_DESTINATION = "9xQeWvG816bUx9EPjHmaT23yvVM2ZWbrrpZb9PusVFin";
const TEST_WEBHOOK_SECRET = `whsec_${randomBytes(32).toString("base64")}`;

function signStandardWebhook({ id, timestamp, body, secret }) {
  const key = Buffer.from(secret.slice("whsec_".length), "base64");
  const digest = createHmac("sha256", key)
    .update(`${id}.${timestamp}.${body}`)
    .digest("base64");
  return {
    "webhook-id": id,
    "webhook-timestamp": String(timestamp),
    "webhook-signature": `v1,${digest}`,
  };
}

function listen(server) {
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      resolve(`http://127.0.0.1:${address.port}`);
    });
  });
}

function close(server) {
  return new Promise((resolve, reject) => {
    server.close((err) => (err ? reject(err) : resolve()));
  });
}

function createMockTsixApi() {
  const calls = [];
  const intentsByKey = new Map();

  const server = createServer((req, res) => {
    const chunks = [];
    req.on("data", (chunk) => chunks.push(chunk));
    req.on("end", () => {
      const rawBody = Buffer.concat(chunks).toString("utf8");
      const url = new URL(req.url ?? "/", "http://localhost");

      if (req.method !== "POST" || url.pathname !== "/v1/payment_intents") {
        res.writeHead(404, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ code: "not_found", message: "Not found" }));
        return;
      }

      if (req.headers.authorization !== `Bearer ${TEST_API_KEY}`) {
        res.writeHead(401, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ code: "unauthorized", message: "Invalid API key" }));
        return;
      }

      const idempotencyKey = req.headers["idempotency-key"];
      const body = JSON.parse(rawBody);
      calls.push({ headers: req.headers, body });

      if (typeof idempotencyKey !== "string" || !idempotencyKey) {
        res.writeHead(400, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ code: "missing_idempotency_key", message: "Idempotency-Key required" }));
        return;
      }

      const existing = intentsByKey.get(idempotencyKey);
      if (existing) {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify(existing));
        return;
      }

      const intentId = `pi_${randomUUID().replace(/-/g, "").slice(0, 16)}`;
      const response = {
        intent: {
          intent_id: intentId,
          revision: 1,
          organization_id: "org_test_001",
          amount: body.amount,
          asset: body.asset,
          network: body.network,
          destination: body.destination,
          purpose: body.purpose,
          expires_at: body.expires_at,
          idempotency_key: idempotencyKey,
          payment_mode: "immediate",
        },
        status: "requires_payment",
      };
      intentsByKey.set(idempotencyKey, response);

      res.writeHead(201, { "Content-Type": "application/json" });
      res.end(JSON.stringify(response));
    });
  });

  return { server, calls };
}

test("end-to-end reference merchant checkout flow", async (t) => {
  const mockTsix = createMockTsixApi();
  const tsixApiBaseUrl = await listen(mockTsix.server);

  const merchantServer = createMerchantServer({
    tsixApiBaseUrl,
    tsixApiKey: TEST_API_KEY,
    webhookSecret: TEST_WEBHOOK_SECRET,
    destination: TEST_DESTINATION,
    asset: DEVNET_USDC_MINT,
    network: "solana-devnet",
  });
  const merchantBaseUrl = await listen(merchantServer);

  t.after(async () => {
    await close(merchantServer);
    await close(mockTsix.server);
  });

  await t.test("order creation forwards Idempotency-Key and base-unit amount and deduplicates retries", async () => {
    const idempotencyKey = "checkout-order-001";
    const orderPayload = {
      amount: "5000000",
      asset: DEVNET_USDC_MINT,
      network: "solana-devnet",
      purpose: "Devnet Sticker Pack",
    };

    const firstRes = await fetch(`${merchantBaseUrl}/orders`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": idempotencyKey,
      },
      body: JSON.stringify(orderPayload),
    });
    assert.equal(firstRes.status, 201);
    const firstOrder = await firstRes.json();

    assert.equal(firstOrder.status, "pending");
    assert.equal(firstOrder.payment_status, "requires_payment");
    assert.equal(firstOrder.amount, "5000000");
    assert.equal(firstOrder.asset, DEVNET_USDC_MINT);
    assert.equal(firstOrder.network, "solana-devnet");
    assert.equal(mockTsix.calls.length, 1);
    assert.equal(mockTsix.calls[0].headers["idempotency-key"], idempotencyKey);
    assert.equal(mockTsix.calls[0].body.amount, "5000000");
    assert.equal(mockTsix.calls[0].body.asset, DEVNET_USDC_MINT);
    assert.equal(mockTsix.calls[0].body.network, "solana-devnet");

    const retryRes = await fetch(`${merchantBaseUrl}/orders`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": idempotencyKey,
      },
      body: JSON.stringify(orderPayload),
    });
    assert.equal(retryRes.status, 200);
    const retryOrder = await retryRes.json();
    assert.equal(retryOrder.order_id, firstOrder.order_id);
    assert.equal(retryOrder.intent_id, firstOrder.intent_id);
    assert.equal(mockTsix.calls.length, 1);

    const mismatchRes = await fetch(`${merchantBaseUrl}/orders`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": idempotencyKey,
      },
      body: JSON.stringify({ ...orderPayload, amount: "6000000" }),
    });
    assert.equal(mismatchRes.status, 422);

    const floatRes = await fetch(`${merchantBaseUrl}/orders`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ ...orderPayload, amount: 5.0 }),
    });
    assert.equal(floatRes.status, 422);
  });

  await t.test("checkout plugin renders accessible, XSS-safe markup without leaking API keys", async () => {
    const session = await createCheckoutSession({
      merchantBaseUrl,
      amount: "12500000",
      asset: DEVNET_USDC_MINT,
      network: "solana-devnet",
      purpose: 'Pro Plan <script>alert("xss")</script>',
      idempotencyKey: "plugin-order-002",
    });

    const markup = renderCheckoutMarkup(session);
    const serializedSession = JSON.stringify(session);

    assert.ok(!serializedSession.includes(TEST_API_KEY), "session must not leak merchant API key");
    assert.ok(!serializedSession.includes(TEST_WEBHOOK_SECRET), "session must not leak webhook secret");
    assert.ok(!markup.includes(TEST_API_KEY), "markup must not leak merchant API key");
    assert.ok(!markup.includes(TEST_WEBHOOK_SECRET), "markup must not leak webhook secret");

    assert.match(markup, /role="region"/);
    assert.match(markup, /aria-live="polite"/);
    assert.match(markup, /12\.50 USDC/);
    assert.match(markup, /href="solana:/);
    assert.ok(markup.includes(session.reference));
    assert.ok(!markup.includes("<script>"), "markup must escape HTML tags");
    assert.ok(markup.includes("&lt;script&gt;alert(&quot;xss&quot;)&lt;/script&gt;"));
  });

  await t.test("webhook verification marks order paid, ignores duplicates, and rejects invalid signatures", async () => {
    const session = await createCheckoutSession({
      merchantBaseUrl,
      amount: "2500000",
      asset: DEVNET_USDC_MINT,
      network: "solana-devnet",
      purpose: "Devnet Hoodie",
      idempotencyKey: "webhook-order-003",
    });

    const eventBody = JSON.stringify({
      type: "payment_intent.succeeded",
      timestamp: "2026-12-14T12:00:00Z",
      data: {
        intent_id: session.order.intent_id,
        amount: "2500000",
        asset: DEVNET_USDC_MINT,
      },
    });
    const nowSeconds = Math.floor(Date.now() / 1000);
    const webhookId = `msg_${randomUUID().replace(/-/g, "")}`;

    const badRes = await fetch(`${merchantBaseUrl}/webhooks/tsix`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "webhook-id": webhookId,
        "webhook-timestamp": String(nowSeconds),
        "webhook-signature": `v1,${Buffer.alloc(32, 7).toString("base64")}`,
      },
      body: eventBody,
    });
    assert.equal(badRes.status, 401);

    const stillPendingRes = await fetch(`${merchantBaseUrl}/orders/${session.order.order_id}`);
    assert.equal((await stillPendingRes.json()).status, "pending");

    const signedHeaders = signStandardWebhook({
      id: webhookId,
      timestamp: nowSeconds,
      body: eventBody,
      secret: TEST_WEBHOOK_SECRET,
    });

    const validRes = await fetch(`${merchantBaseUrl}/webhooks/tsix`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        ...signedHeaders,
      },
      body: eventBody,
    });
    assert.equal(validRes.status, 200);
    const validPayload = await validRes.json();
    assert.equal(validPayload.received, true);
    assert.equal(validPayload.duplicate, false);
    assert.equal(validPayload.status, "paid");

    const settledOrder = await pollOrderStatus({
      merchantBaseUrl,
      orderId: session.order.order_id,
      intervalMs: 10,
      maxAttempts: 5,
    });
    assert.equal(settledOrder.status, "paid");
    assert.equal(settledOrder.payment_status, "succeeded");
    assert.equal(settledOrder.paid_at, "2026-12-14T12:00:00Z");

    const dupRes = await fetch(`${merchantBaseUrl}/webhooks/tsix`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        ...signedHeaders,
      },
      body: eventBody,
    });
    assert.equal(dupRes.status, 200);
    const dupPayload = await dupRes.json();
    assert.equal(dupPayload.received, true);
    assert.equal(dupPayload.duplicate, true);

    const afterDupRes = await fetch(`${merchantBaseUrl}/orders/${session.order.order_id}`);
    const afterDupOrder = await afterDupRes.json();
    assert.equal(afterDupOrder.status, "paid");
    assert.equal(afterDupOrder.paid_at, "2026-12-14T12:00:00Z");
  });
});
