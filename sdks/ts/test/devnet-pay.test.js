import assert from "node:assert/strict";
import { createHmac } from "node:crypto";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { test } from "node:test";
import { generateText, stepCountIs } from "ai";
import { MockLanguageModelV4 } from "ai/test";
import { Money, verifyWebhook } from "@tsix/sdk";
import { agentCredential, readAgentBudget } from "@tsix/sdk/agent-budget";
import { inspectAgentTransaction } from "@tsix/sdk/agent-inspection";
import { createPaymentIntent, getPaymentIntent } from "@tsix/sdk/payments";
import { createTsixTools } from "@tsix/sdk/vercel-ai";

const SETTLEMENT = JSON.parse(
  readFileSync(new URL("../../../deploy/devnet/settlement.json", import.meta.url), "utf8"),
);
const DEVNET_SETTLEMENT_PROGRAM = "9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1";
const DEVNET_USDC_MINT = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU";
const DEVNET_TREASURY = SETTLEMENT.treasury;
const PAYER = "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU";
const SOURCE_TOKEN_ACCOUNT = "9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM";
const WIRE_TRANSACTION = "ZGV2bmV0IHNldHRsZW1lbnQgd2lyZSB0cmFuc2FjdGlvbg==";
const ORGANIZATION_ID = "devnet-org";
const AGENT_ID = "treasury-agent";
const READ_TOKEN = "devnet-payments-read-token";
const WRITE_TOKEN = "devnet-payments-write-token";
const WEBHOOK_KEY = Buffer.alloc(32, 42);
const WEBHOOK_SECRET = "whsec_" + WEBHOOK_KEY.toString("base64");
const PAYMENT_AMOUNT = "1250000";
const INITIAL_LIMIT = "5000000";

const MODEL_USAGE = {
  inputTokens: { total: 0, noCache: 0, cacheRead: 0, cacheWrite: 0 },
  outputTokens: { total: 0, text: 0, reasoning: 0 },
};

function signWebhookDelivery(eventId, payload, timestamp = Math.floor(Date.now() / 1000)) {
  const rawBody = Buffer.from(JSON.stringify(payload), "utf8");
  const signature = createHmac("sha256", WEBHOOK_KEY)
    .update(`${eventId}.${timestamp}.`)
    .update(rawBody)
    .digest("base64");
  const headers = new Headers({
    "Content-Type": "application/json",
    "Webhook-Id": eventId,
    "Webhook-Timestamp": String(timestamp),
    "Webhook-Signature": `v1,${signature}`,
  });
  return { rawBody, headers };
}

async function startDevnetContractServer(t) {
  let slot = 350_000_100n;
  let settledAmount = 0n;
  const limitAmount = BigInt(INITIAL_LIMIT);
  const intents = new Map();
  const byIdempotencyKey = new Map();
  const deliveries = [];
  const requests = [];

  const server = createServer(async (request, response) => {
    let raw = "";
    for await (const chunk of request) raw += chunk;
    const parsedBody = raw ? JSON.parse(raw) : undefined;
    requests.push({
      method: request.method,
      url: request.url,
      authorization: request.headers.authorization,
      idempotencyKey: request.headers["idempotency-key"],
      signature: request.headers["x-tsix-signature"],
      timestamp: request.headers["x-tsix-timestamp"],
      nonce: request.headers["x-tsix-nonce"],
      body: parsedBody,
    });
    response.setHeader("Content-Type", "application/json");

    const budgetPath = `/v1/organizations/${ORGANIZATION_ID}/agents/${AGENT_ID}/budget`;
    if (request.method === "GET" && request.url === budgetPath) {
      if (!request.headers["x-tsix-signature"] || !request.headers["x-tsix-timestamp"] || !request.headers["x-tsix-nonce"]) {
        response.statusCode = 401;
        response.end(JSON.stringify({ code: "unauthorized", message: "missing agent signature" }));
        return;
      }
      response.end(JSON.stringify({
        organization_id: ORGANIZATION_ID,
        agent_id: AGENT_ID,
        as_of_slot: slot.toString(),
        limits: [{
          mint: DEVNET_USDC_MINT,
          limit: limitAmount.toString(),
          remaining: (limitAmount - settledAmount).toString(),
          settled: settledAmount.toString(),
          unresolved: "0",
          window_slots: "9000",
        }],
      }));
      return;
    }

    const inspectPath = `/v1/organizations/${ORGANIZATION_ID}/agents/${AGENT_ID}/inspections`;
    if (request.method === "POST" && request.url === inspectPath) {
      if (!request.headers["x-tsix-signature"] || !request.headers["x-tsix-timestamp"] || !request.headers["x-tsix-nonce"]) {
        response.statusCode = 401;
        response.end(JSON.stringify({ code: "unauthorized", message: "missing agent signature" }));
        return;
      }
      slot += 1n;
      const declared = parsedBody?.intent;
      const withinLimit =
        declared?.mint === DEVNET_USDC_MINT &&
        declared?.decimals === 6 &&
        /^[1-9]\d*$/.test(declared?.amount ?? "") &&
        BigInt(declared.amount) <= limitAmount - settledAmount;
      response.end(JSON.stringify({
        organization_id: ORGANIZATION_ID,
        agent_id: AGENT_ID,
        verdict: withinLimit ? "allow" : "deny",
        reasons: withinLimit ? [] : [{ code: "budget_exceeded" }],
        as_of_slot: slot.toString(),
      }));
      return;
    }

    if (request.method === "POST" && request.url === "/v1/payment_intents") {
      if (request.headers.authorization !== `Bearer ${WRITE_TOKEN}`) {
        response.statusCode = 401;
        response.end(JSON.stringify({ code: "unauthorized", message: "invalid write token" }));
        return;
      }
      const key = request.headers["idempotency-key"];
      if (!key) {
        response.statusCode = 400;
        response.end(JSON.stringify({ code: "missing_idempotency_key", message: "Idempotency-Key required" }));
        return;
      }
      const existing = byIdempotencyKey.get(key);
      if (existing) {
        const same =
          existing.intent.amount === parsedBody.amount &&
          existing.intent.asset === parsedBody.asset &&
          existing.intent.destination === parsedBody.destination &&
          existing.intent.network === parsedBody.network;
        if (!same) {
          response.statusCode = 422;
          response.end(JSON.stringify({ code: "idempotency_conflict", message: "key reused with different terms" }));
          return;
        }
        response.statusCode = 201;
        response.end(JSON.stringify(existing));
        return;
      }
      if (parsedBody.network !== "solana-devnet" || parsedBody.asset !== DEVNET_USDC_MINT || !/^[1-9]\d*$/.test(parsedBody.amount ?? "")) {
        response.statusCode = 400;
        response.end(JSON.stringify({ code: "invalid_request", message: "invalid devnet USDC payment intent" }));
        return;
      }
      const intentId = `pi_devnet_${intents.size + 1}`;
      const record = {
        intent: {
          intent_id: intentId,
          revision: 1,
          organization_id: ORGANIZATION_ID,
          amount: parsedBody.amount,
          asset: parsedBody.asset,
          network: parsedBody.network,
          destination: parsedBody.destination,
          expires_at: parsedBody.expires_at ?? "2030-01-01T00:00:00Z",
          idempotency_key: key,
          payment_mode: "immediate",
        },
        status: "requires_payment",
      };
      intents.set(intentId, record);
      byIdempotencyKey.set(key, record);
      response.statusCode = 201;
      response.end(JSON.stringify(record));
      return;
    }

    const getMatch = /^\/v1\/payment_intents\/([A-Za-z0-9_-]+)$/.exec(request.url ?? "");
    if (request.method === "GET" && getMatch) {
      if (request.headers.authorization !== `Bearer ${READ_TOKEN}`) {
        response.statusCode = 401;
        response.end(JSON.stringify({ code: "unauthorized", message: "invalid read token" }));
        return;
      }
      const record = intents.get(getMatch[1]);
      if (!record) {
        response.statusCode = 404;
        response.end(JSON.stringify({ code: "not_found", message: "intent not found" }));
        return;
      }
      response.end(JSON.stringify(record));
      return;
    }

    response.statusCode = 404;
    response.end(JSON.stringify({ code: "not_found", message: "route not found" }));
  }).listen(0, "127.0.0.1");

  t.after(() => server.close());
  await once(server, "listening");

  function confirmSettlement(intentId) {
    const record = intents.get(intentId);
    assert.ok(record, `intent ${intentId} must exist before settlement`);
    slot += 2n;
    settledAmount += BigInt(record.intent.amount);
    record.intent.revision += 1;
    record.status = "succeeded";
    const event = {
      id: `evt_${intentId}_settled`,
      type: "payment_intent.succeeded",
      cluster: "devnet",
      program_id: DEVNET_SETTLEMENT_PROGRAM,
      slot: slot.toString(),
      signature: SETTLEMENT.deploySignature,
      data: {
        intent_id: intentId,
        status: "succeeded",
        amount: record.intent.amount,
        asset: record.intent.asset,
        destination: record.intent.destination,
        network: record.intent.network,
      },
    };
    const delivery = signWebhookDelivery(event.id, event);
    deliveries.push({ event, ...delivery });
    return delivery;
  }

  return {
    baseUrl: `http://127.0.0.1:${server.address().port}`,
    requests,
    deliveries,
    confirmSettlement,
  };
}

async function callAsModel(toolSet, toolName, input) {
  const model = new MockLanguageModelV4({
    doGenerate: [
      {
        content: [{ type: "tool-call", toolCallId: "call_1", toolName, input: JSON.stringify(input) }],
        finishReason: { unified: "tool-calls", raw: undefined },
        usage: MODEL_USAGE,
      },
      { content: [{ type: "text", text: "done" }], finishReason: { unified: "stop", raw: undefined }, usage: MODEL_USAGE },
    ],
  });
  const result = await generateText({ model, tools: toolSet, prompt: "Execute devnet payment step.", stopWhen: stepCountIs(2) });
  return result.steps[0].content.find(({ type }) => type === "tool-result" || type === "tool-error");
}

test("devnet manifest matches expected settlement program ID", () => {
  assert.equal(SETTLEMENT.cluster, "devnet");
  assert.equal(SETTLEMENT.programId, DEVNET_SETTLEMENT_PROGRAM);
});

test("TS SDK (#82) executes end-to-end devnet payment flow with settlement and webhook verification", async (t) => {
  const server = await startDevnetContractServer(t);
  const { privateKey } = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  const credential = agentCredential({
    baseUrl: server.baseUrl,
    organizationId: ORGANIZATION_ID,
    agentId: AGENT_ID,
    privateKey,
  });
  const payment = new Money(PAYMENT_AMOUNT, DEVNET_USDC_MINT);

  const initialBudget = await readAgentBudget(credential);
  assert.equal(initialBudget.limits[0].mint, DEVNET_USDC_MINT);
  assert.equal(initialBudget.limits[0].remaining, INITIAL_LIMIT);

  const inspection = await inspectAgentTransaction(credential, {
    transaction: WIRE_TRANSACTION,
    intent: {
      payer: PAYER,
      source_token_account: SOURCE_TOKEN_ACCOUNT,
      destination_token_account: DEVNET_TREASURY,
      mint: payment.mint,
      amount: payment.amount,
      decimals: 6,
    },
  });
  assert.equal(inspection.verdict, "allow");
  assert.deepEqual(inspection.reasons, []);

  const idempotencyKey = "devnet-ts-sdk-payment-0001";
  const intentBody = {
    amount: payment.amount.toString(),
    asset: payment.mint,
    network: "solana-devnet",
    destination: DEVNET_TREASURY,
    expires_at: "2030-01-01T00:00:00Z",
  };
  const created = await createPaymentIntent({
    baseUrl: server.baseUrl,
    auth: WRITE_TOKEN,
    headers: { "Idempotency-Key": idempotencyKey },
    body: intentBody,
  });
  assert.equal(created.response.status, 201);
  assert.equal(created.data.status, "requires_payment");
  assert.equal(created.data.intent.amount, PAYMENT_AMOUNT);
  assert.equal(created.data.intent.asset, DEVNET_USDC_MINT);
  assert.equal(created.data.intent.idempotency_key, idempotencyKey);

  const retried = await createPaymentIntent({
    baseUrl: server.baseUrl,
    auth: WRITE_TOKEN,
    headers: { "Idempotency-Key": idempotencyKey },
    body: intentBody,
  });
  assert.equal(retried.data.intent.intent_id, created.data.intent.intent_id);

  const delivery = server.confirmSettlement(created.data.intent.intent_id);

  const settled = await getPaymentIntent({
    baseUrl: server.baseUrl,
    auth: READ_TOKEN,
    path: { intent_id: created.data.intent.intent_id },
  });
  assert.equal(settled.response.status, 200);
  assert.equal(settled.data.status, "succeeded");

  const updatedBudget = await readAgentBudget(credential);
  assert.equal(updatedBudget.limits[0].settled, PAYMENT_AMOUNT);
  assert.equal(updatedBudget.limits[0].remaining, (BigInt(INITIAL_LIMIT) - payment.amount).toString());

  assert.equal(await verifyWebhook(delivery.rawBody, delivery.headers, WEBHOOK_SECRET), true);
  assert.equal(await verifyWebhook(delivery.rawBody.subarray(1), delivery.headers, WEBHOOK_SECRET), false);
});

test("Vercel AI SDK adapter (#87) executes end-to-end devnet payment flow", async (t) => {
  const server = await startDevnetContractServer(t);
  const { privateKey } = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  const toolSet = createTsixTools({
    baseUrl: server.baseUrl,
    token: READ_TOKEN,
    paymentRequests: {
      token: WRITE_TOKEN,
      network: "solana-devnet",
      assets: [{ mint: DEVNET_USDC_MINT, maxAmount: INITIAL_LIMIT }],
      destinations: [DEVNET_TREASURY],
    },
    agent: {
      baseUrl: server.baseUrl,
      organizationId: ORGANIZATION_ID,
      agentId: AGENT_ID,
      privateKey,
    },
  });

  const budgetCall = await callAsModel(toolSet, "get_budget", {});
  assert.equal(budgetCall.type, "tool-result");
  assert.equal(budgetCall.output.limits[0].mint, DEVNET_USDC_MINT);
  assert.equal(budgetCall.output.limits[0].remaining, INITIAL_LIMIT);

  const inspectCall = await callAsModel(toolSet, "inspect_transaction", {
    transaction: WIRE_TRANSACTION,
    payer: PAYER,
    source_token_account: SOURCE_TOKEN_ACCOUNT,
    destination_token_account: DEVNET_TREASURY,
    mint: DEVNET_USDC_MINT,
    amount: PAYMENT_AMOUNT,
    decimals: 6,
  });
  assert.equal(inspectCall.type, "tool-result");
  assert.equal(inspectCall.output.verdict, "allow");
  assert.deepEqual(inspectCall.output.reasons, []);

  const idempotencyKey = "devnet-vercel-ai-payment-0001";
  const createCall = await callAsModel(toolSet, "create_payment_intent", {
    amount: PAYMENT_AMOUNT,
    asset: DEVNET_USDC_MINT,
    destination: DEVNET_TREASURY,
    idempotency_key: idempotencyKey,
  });
  assert.equal(createCall.type, "tool-result");
  assert.equal(createCall.output.status, "requires_payment");
  assert.equal(createCall.output.amount, PAYMENT_AMOUNT);
  assert.equal(createCall.output.asset, DEVNET_USDC_MINT);
  assert.equal(createCall.output.network, "solana-devnet");

  const delivery = server.confirmSettlement(createCall.output.intent_id);

  const statusCall = await callAsModel(toolSet, "get_payment_status", {
    intent_id: createCall.output.intent_id,
  });
  assert.equal(statusCall.type, "tool-result");
  assert.deepEqual(statusCall.output, {
    intent_id: createCall.output.intent_id,
    status: "succeeded",
  });

  assert.equal(await verifyWebhook(delivery.rawBody, delivery.headers, WEBHOOK_SECRET), true);
  assert.equal(
    server.requests.some((req) => req.method === "POST" && req.url === "/v1/payment_intents" && req.idempotencyKey === idempotencyKey),
    true,
  );
});
