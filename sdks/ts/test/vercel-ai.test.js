import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { createServer } from "node:http";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { generateText, stepCountIs } from "ai";
import { MockLanguageModelV4 } from "ai/test";
import { createTsixTools } from "@tsix/sdk/vercel-ai";

const readToken = "payment-read-test-fixture";
const writeToken = "payment-write-test-fixture";
const leaked = "upstream-detail-must-not-reach-model";
const mint = "So11111111111111111111111111111111111111112";
const otherMint = "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB";
const destination = "11111111111111111111111111111111";
const key = "agent-request-0001";
const usage = {
  inputTokens: { total: 0, noCache: 0, cacheRead: 0, cacheWrite: 0 },
  outputTokens: { total: 0, text: 0, reasoning: 0 },
};

async function startPayments(t) {
  const requests = [];
  const server = createServer(async (request, response) => {
    let body = "";
    for await (const chunk of request) body += chunk;
    requests.push({
      method: request.method,
      path: request.url,
      authorization: request.headers.authorization,
      idempotencyKey: request.headers["idempotency-key"],
      body: body ? JSON.parse(body) : undefined,
    });
    response.setHeader("Content-Type", "application/json");
    const read = /^\/v1\/payment_intents\/(pi_waiting|pi_created)$/.exec(request.url);
    if (request.method === "GET" && read) {
      response.end(JSON.stringify({ intent: intent({ intent_id: read[1] }), status: "requires_payment" }));
      return;
    }
    if (request.method === "POST" && request.url === "/v1/payment_intents") {
      const sent = JSON.parse(body);
      if (sent.amount === "13") {
        response.destroy();
        return;
      }
      if (sent.amount === "19") {
        response.statusCode = 413;
        response.end(JSON.stringify({ code: "request_too_large", message: leaked }));
        return;
      }
      if (sent.amount === "17") {
        response.statusCode = 422;
        response.end(JSON.stringify({ code: "idempotency_conflict", message: leaked }));
        return;
      }
      response.statusCode = 201;
      response.end(JSON.stringify({
        intent: intent({ ...sent, intent_id: "pi_created", idempotency_key: request.headers["idempotency-key"] }),
        status: "requires_payment",
      }));
      return;
    }
    response.statusCode = 501;
    response.end(JSON.stringify({ code: "payment_intents_unavailable", message: leaked }));
  }).listen(0, "127.0.0.1");
  t.after(() => server.close());
  await once(server, "listening");
  return { requests, baseUrl: `http://127.0.0.1:${server.address().port}` };
}

function intent(fields) {
  return {
    revision: 1,
    organization_id: "org_private",
    amount: "250",
    asset: mint,
    network: "solana-devnet",
    destination,
    expires_at: "2030-01-01T00:00:00Z",
    idempotency_key: key,
    payment_mode: "immediate",
    ...fields,
  };
}

function tools(baseUrl, extra = {}) {
  return createTsixTools({
    baseUrl,
    token: readToken,
    paymentRequests: {
      token: writeToken,
      network: "solana-devnet",
      assets: [{ mint, maxAmount: "1000" }],
      destinations: [destination],
    },
    ...extra,
  });
}

async function callAsModel(toolSet, toolName, input) {
  const model = new MockLanguageModelV4({
    doGenerate: [
      {
        content: [{ type: "tool-call", toolCallId: "call_1", toolName, input: JSON.stringify(input) }],
        finishReason: { unified: "tool-calls", raw: undefined },
        usage,
      },
      { content: [{ type: "text", text: "done" }], finishReason: { unified: "stop", raw: undefined }, usage },
    ],
  });
  const result = await generateText({ model, tools: toolSet, prompt: "Use the tool.", stopWhen: stepCountIs(2) });
  const part = result.steps[0].content.find(({ type }) => type === "tool-result" || type === "tool-error");
  const seenByModel = JSON.stringify(model.doGenerateCalls[1].prompt);
  return { part, seenByModel };
}

test("get_payment_status reads the intent through the generated client", async (t) => {
  const payments = await startPayments(t);
  const { part, seenByModel } = await callAsModel(tools(payments.baseUrl), "get_payment_status", { intent_id: "pi_waiting" });
  assert.equal(part.type, "tool-result");
  assert.deepEqual(part.output, { intent_id: "pi_waiting", status: "requires_payment" });
  assert.ok(!seenByModel.includes("org_private"));
  assert.deepEqual(payments.requests, [{
    method: "GET",
    path: "/v1/payment_intents/pi_waiting",
    authorization: `Bearer ${readToken}`,
    idempotencyKey: undefined,
    body: undefined,
  }]);
});

test("get_payment_status hides upstream error bodies from the model", async (t) => {
  const payments = await startPayments(t);
  const { part, seenByModel } = await callAsModel(tools(payments.baseUrl), "get_payment_status", { intent_id: "pi_unavailable" });
  assert.equal(part.type, "tool-error");
  assert.equal(part.error.message, "This Payments deployment does not provide intent status.");
  assert.ok(seenByModel.includes("This Payments deployment does not provide intent status."));
  assert.ok(!seenByModel.includes(leaked));
  assert.deepEqual(payments.requests.map(({ path }) => path), ["/v1/payment_intents/pi_unavailable"]);
});

test("invalid intent ids are rejected before any request", async (t) => {
  const payments = await startPayments(t);
  const toolSet = tools(payments.baseUrl);
  for (const input of [{ intent_id: "bad id" }, { intent_id: "../health" }, { intent_id: "" }, { intent_id: "pi_waiting", extra: 1 }]) {
    const { part } = await callAsModel(toolSet, "get_payment_status", input);
    assert.equal(part.type, "tool-error", JSON.stringify(input));
  }
  await assert.rejects(toolSet.get_payment_status.execute({ intent_id: "a/b" }, {}), /The tool arguments are invalid/);
  assert.deepEqual(payments.requests, []);
});

test("create_payment_intent sends the explicit key, configured network and integer amount", async (t) => {
  const payments = await startPayments(t);
  const input = { amount: "250", asset: mint, destination, idempotency_key: key };
  const { part } = await callAsModel(tools(payments.baseUrl), "create_payment_intent", input);
  assert.equal(part.type, "tool-result");
  assert.deepEqual(part.output, {
    intent_id: "pi_created",
    status: "requires_payment",
    amount: "250",
    asset: mint,
    network: "solana-devnet",
    destination,
    expires_at: payments.requests[0].body.expires_at,
  });
  const [request] = payments.requests;
  assert.equal(request.method, "POST");
  assert.equal(request.path, "/v1/payment_intents");
  assert.equal(request.authorization, `Bearer ${writeToken}`);
  assert.equal(request.idempotencyKey, key);
  assert.deepEqual(Object.keys(request.body).sort(), ["amount", "asset", "destination", "expires_at", "network"]);
  assert.equal(request.body.amount, "250");
  assert.equal(request.body.network, "solana-devnet");
  assert.match(request.body.expires_at, /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/);
});

test("create_payment_intent refuses terms outside the developer allowlist", async (t) => {
  const payments = await startPayments(t);
  const toolSet = tools(payments.baseUrl);
  const valid = { amount: "250", asset: mint, destination, idempotency_key: key };
  for (const input of [
    { ...valid, asset: otherMint },
    { ...valid, destination: "SysvarRent111111111111111111111111111111111" },
    { ...valid, amount: "1001" },
    { ...valid, amount: "0" },
    { ...valid, amount: "1.5" },
    { ...valid, amount: 250 },
    { ...valid, network: "solana-mainnet" },
    { ...valid, idempotency_key: undefined },
    { ...valid, idempotency_key: "short" },
  ]) {
    const { part } = await callAsModel(toolSet, "create_payment_intent", input);
    assert.equal(part.type, "tool-error", JSON.stringify(input));
  }
  assert.deepEqual(payments.requests, []);
});

test("create_payment_intent retries with the same body and refuses a reused key with new terms", async (t) => {
  const payments = await startPayments(t);
  const toolSet = tools(payments.baseUrl);
  const input = { amount: "250", asset: mint, destination, purpose: "invoice 7", idempotency_key: key };
  await toolSet.create_payment_intent.execute(input, {});
  await toolSet.create_payment_intent.execute(input, {});
  await assert.rejects(
    toolSet.create_payment_intent.execute({ ...input, amount: "251" }, {}),
    /already used with different terms/,
  );
  assert.equal(payments.requests.length, 2);
  assert.deepEqual(payments.requests[1], payments.requests[0]);
});

test("create_payment_intent reports a dropped connection as an unknown outcome", async (t) => {
  const payments = await startPayments(t);
  const input = { amount: "13", asset: mint, destination, idempotency_key: key };
  const { part, seenByModel } = await callAsModel(tools(payments.baseUrl), "create_payment_intent", input);
  assert.equal(part.type, "tool-error");
  assert.match(part.error.message, /outcome is unknown.*same idempotency_key/);
  assert.doesNotMatch(seenByModel, /failed/i);
});

test("create_payment_intent maps rejections to fixed messages", async (t) => {
  const payments = await startPayments(t);
  const input = { amount: "17", asset: mint, destination, idempotency_key: key };
  const { part, seenByModel } = await callAsModel(tools(payments.baseUrl), "create_payment_intent", input);
  assert.equal(part.type, "tool-error");
  assert.equal(part.error.message, "Payments rejected the terms, or this idempotency_key was already used with different terms.");
  assert.ok(!seenByModel.includes(leaked));
});

test("create_payment_intent reports an oversized request as rejected, not unknown", async (t) => {
  const payments = await startPayments(t);
  const input = { amount: "19", asset: mint, destination, idempotency_key: key };
  const { part, seenByModel } = await callAsModel(tools(payments.baseUrl), "create_payment_intent", input);
  assert.equal(part.type, "tool-error");
  assert.equal(part.error.message, "Payments rejected the payment intent request.");
  assert.ok(!seenByModel.includes(leaked));
});

test("payment creation is absent unless the developer configures it", () => {
  const toolSet = createTsixTools({ baseUrl: "https://payments.example", token: readToken });
  assert.deepEqual(Object.keys(toolSet), ["get_payment_status"]);
});

test("configuration rejects insecure endpoints and unbounded policies", () => {
  assert.throws(() => createTsixTools({ baseUrl: "http://payments.example", token: readToken }), /HTTPS or loopback/);
  assert.throws(() => createTsixTools({ baseUrl: "https://payments.example?x=1", token: readToken }), /HTTPS or loopback/);
  assert.throws(() => createTsixTools({ baseUrl: "https://payments.example", token: "a b" }), /token/);
  const paymentRequests = { token: writeToken, network: "solana-devnet", assets: [{ mint, maxAmount: "1000" }], destinations: [destination] };
  const make = (overrides) => createTsixTools({
    baseUrl: "https://payments.example",
    token: readToken,
    paymentRequests: { ...paymentRequests, ...overrides },
  });
  assert.throws(() => make({ network: "solana-mainnet" }), /network/);
  assert.throws(() => make({ assets: [] }), /assets/);
  assert.throws(() => make({ assets: [{ mint, maxAmount: 1000 }] }), /amount/);
  assert.throws(() => make({ assets: [{ mint: "USDC", maxAmount: "1000" }] }), /mint/);
  assert.throws(() => make({ destinations: ["not-an-address"] }), /destinations/);
  assert.throws(() => make({ token: undefined }), /token/);
});

test("example agent creates an intent and reports its status", { timeout: 15_000 }, async (t) => {
  const payments = await startPayments(t);
  const entry = fileURLToPath(new URL("../examples/vercel-ai-agent.js", import.meta.url));
  const { stdout } = await promisify(execFile)(process.execPath, [entry], {
    env: {
      TSIX_PAYMENTS_BASE_URL: payments.baseUrl,
      TSIX_PAYMENTS_READ_TOKEN: readToken,
      TSIX_PAYMENTS_WRITE_TOKEN: writeToken,
      TSIX_EXAMPLE_MINT: mint,
      TSIX_EXAMPLE_DESTINATION: destination,
      TSIX_EXAMPLE_AMOUNT: "250",
      TSIX_EXAMPLE_IDEMPOTENCY_KEY: key,
    },
    timeout: 10_000,
  });
  assert.equal(stdout.trim(), "Payment intent pi_created is requires_payment.");
  assert.deepEqual(payments.requests.map(({ method, path, idempotencyKey }) => [method, path, idempotencyKey]), [
    ["POST", "/v1/payment_intents", key],
    ["GET", "/v1/payment_intents/pi_created", undefined],
  ]);
});

test("get_budget is offered only with an agent credential and reads that agent's signed budget", async (t) => {
  const payments = await startPayments(t);
  assert.ok(!("get_budget" in tools(payments.baseUrl)));
  const reads = [];
  const agentControl = createServer((request, response) => {
    reads.push([request.method, request.url, Boolean(request.headers["x-tsix-signature"])]);
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify({
      organization_id: "acme",
      agent_id: "worker",
      as_of_slot: "77",
      limits: [{ mint, limit: "900", remaining: "400", settled: "500", unresolved: "0", window_slots: "9000" }],
      note: leaked,
    }));
  }).listen(0, "127.0.0.1");
  t.after(() => agentControl.close());
  await once(agentControl, "listening");
  const { privateKey } = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  const agent = { baseUrl: `http://127.0.0.1:${agentControl.address().port}`, organizationId: "acme", agentId: "worker", privateKey };
  const toolSet = tools(payments.baseUrl, { agent });
  const { part, seenByModel } = await callAsModel(toolSet, "get_budget", {});
  assert.equal(part.type, "tool-result");
  assert.deepEqual(part.output, {
    organization_id: "acme",
    agent_id: "worker",
    as_of_slot: "77",
    limits: [{ mint, limit: "900", remaining: "400", settled: "500", unresolved: "0", window_slots: "9000" }],
  });
  assert.ok(!seenByModel.includes(leaked));
  const refused = await callAsModel(toolSet, "get_budget", { agent_id: "other" });
  assert.equal(refused.part.type, "tool-error");
  assert.deepEqual(reads, [["GET", "/v1/organizations/acme/agents/worker/budget", true]]);
  assert.deepEqual(payments.requests, []);
});

test("get_budget reports an unavailable budget source with a fixed message", async (t) => {
  const payments = await startPayments(t);
  const agentControl = createServer((request, response) => {
    response.statusCode = 503;
    response.end(leaked);
  }).listen(0, "127.0.0.1");
  t.after(() => agentControl.close());
  await once(agentControl, "listening");
  const { privateKey } = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  const agent = { baseUrl: `http://127.0.0.1:${agentControl.address().port}`, organizationId: "acme", agentId: "worker", privateKey };
  const { part, seenByModel } = await callAsModel(tools(payments.baseUrl, { agent }), "get_budget", {});
  assert.equal(part.type, "tool-error");
  assert.equal(part.error.message, "Agent Control budget data is unavailable.");
  assert.ok(!seenByModel.includes(leaked));
});
async function startInspections(t, reply) {
  const reads = [];
  const agentControl = createServer(async (request, response) => {
    let body = "";
    for await (const chunk of request) body += chunk;
    reads.push([request.method, request.url, Boolean(request.headers["x-tsix-signature"]), body ? JSON.parse(body) : undefined]);
    const [status, payload] = reply(reads.length);
    response.statusCode = status;
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify(payload));
  }).listen(0, "127.0.0.1");
  t.after(() => agentControl.close());
  await once(agentControl, "listening");
  const { privateKey } = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  const agent = { baseUrl: `http://127.0.0.1:${agentControl.address().port}`, organizationId: "acme", agentId: "worker", privateKey };
  return { reads, agent };
}

const inspectInput = {
  transaction: "Zml4dHVyZSB3aXJlIHRyYW5zYWN0aW9uIGJ5dGVz",
  payer: "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
  source_token_account: "9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM",
  destination_token_account: otherMint,
  mint,
  amount: "250",
  decimals: 9,
};

test("inspect_transaction is offered only with an agent credential and returns the signed verdict", async (t) => {
  const payments = await startPayments(t);
  assert.ok(!("inspect_transaction" in tools(payments.baseUrl)));
  const { reads, agent } = await startInspections(t, (call) => [200, call === 1
    ? { organization_id: "acme", agent_id: "worker", verdict: "allow", reasons: [], as_of_slot: "77", note: leaked }
    : { organization_id: "acme", agent_id: "worker", verdict: "deny", reasons: [{ code: "amount_mismatch", instruction: 2 }], as_of_slot: "78" }]);
  const toolSet = tools(payments.baseUrl, { agent });
  assert.deepEqual(Object.keys(toolSet), ["get_payment_status", "get_budget", "inspect_transaction", "create_payment_intent"]);
  const allowed = await callAsModel(toolSet, "inspect_transaction", inspectInput);
  assert.equal(allowed.part.type, "tool-result");
  assert.deepEqual(allowed.part.output, { organization_id: "acme", agent_id: "worker", verdict: "allow", reasons: [], as_of_slot: "77" });
  assert.ok(!allowed.seenByModel.includes(leaked));
  const denied = await callAsModel(toolSet, "inspect_transaction", { ...inspectInput, amount: "251" });
  assert.deepEqual(denied.part.output, {
    organization_id: "acme",
    agent_id: "worker",
    verdict: "deny",
    reasons: [{ code: "amount_mismatch", instruction: 2 }],
    as_of_slot: "78",
  });
  const { transaction, ...intent } = inspectInput;
  assert.deepEqual(reads, [
    ["POST", "/v1/organizations/acme/agents/worker/inspections", true, { transaction, intent }],
    ["POST", "/v1/organizations/acme/agents/worker/inspections", true, { transaction, intent: { ...intent, amount: "251" } }],
  ]);
  assert.deepEqual(payments.requests, []);
});

test("inspect_transaction refuses float amounts and malformed arguments before any request", async (t) => {
  const payments = await startPayments(t);
  const { reads, agent } = await startInspections(t, () => [500, { message: leaked }]);
  const toolSet = tools(payments.baseUrl, { agent });
  for (const input of [
    { ...inspectInput, amount: 250 },
    { ...inspectInput, amount: "2.5" },
    { ...inspectInput, amount: "0" },
    { ...inspectInput, mint: "USDC" },
    { ...inspectInput, decimals: 6.5 },
    { ...inspectInput, transaction: "not base64!" },
    { ...inspectInput, agent_id: "other" },
  ]) {
    const { part } = await callAsModel(toolSet, "inspect_transaction", input);
    assert.equal(part.type, "tool-error", JSON.stringify(input));
  }
  assert.deepEqual(reads, []);
});

test("inspect_transaction reports Agent Control errors with fixed messages", async (t) => {
  const payments = await startPayments(t);
  const { reads, agent } = await startInspections(t, () => [503, { message: leaked }]);
  const { part, seenByModel } = await callAsModel(tools(payments.baseUrl, { agent }), "inspect_transaction", inspectInput);
  assert.equal(part.type, "tool-error");
  assert.equal(part.error.message, "Agent Control policy data is unavailable.");
  assert.ok(!seenByModel.includes(leaked));
  assert.equal(reads.length, 1);
});