import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { EventEmitter, once } from "node:events";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { Client } from "@modelcontextprotocol/client";
import { StdioClientTransport } from "@modelcontextprotocol/client/stdio";

const entry = fileURLToPath(new URL("../src/stdio.js", import.meta.url));
const fixtureToken = "payment-read-test-fixture";

test("stdio rejects an insecure remote Payments URL before starting", async () => {
  await assert.rejects(promisify(execFile)(process.execPath, [entry], {
    env: { TSIX_PAYMENTS_BASE_URL: "http://payments.example", TSIX_PAYMENTS_READ_TOKEN: fixtureToken },
    timeout: 5_000,
  }), (error) => {
    assert.equal(error.code, 1);
    assert.equal(error.stdout, "");
    assert.match(error.stderr, /Set TSIX_PAYMENTS_BASE_URL/);
    assert.ok(!error.stderr.includes(fixtureToken));
    return true;
  });
});

for (const era of ["legacy", "modern"]) {
  test(`stdio exposes read-only payment status to a ${era} client`, { timeout: 15_000 }, async (t) => {
    const requests = [];
    const slowRequest = new EventEmitter();
    const payments = createServer((request, response) => {
      requests.push([request.method, request.url, request.headers.authorization]);
      response.setHeader("Content-Type", "application/json");
      if (request.url === "/v1/payment_intents/pi_slow") {
        response.once("close", () => slowRequest.emit("closed"));
        slowRequest.emit("started");
        return;
      }
      if (request.url === "/v1/payment_intents/pi_waiting") {
        response.end(JSON.stringify({
          intent: { intent_id: "pi_waiting", organization_id: "org_private" },
          status: "requires_payment",
        }));
        return;
      }
      response.statusCode = 501;
      response.end(JSON.stringify({ code: "payment_intents_unavailable", message: fixtureToken }));
    }).listen(0, "127.0.0.1");
    t.after(() => payments.close());
    await once(payments, "listening");

    const client = new Client({ name: "tsix-stdio-test", version: "1.0.0" }, {
      versionNegotiation: { mode: era === "legacy" ? "legacy" : { pin: "2026-07-28" } },
    });
    t.after(() => client.close());
    await client.connect(new StdioClientTransport({
      command: process.execPath,
      args: [entry],
      env: {
        TSIX_PAYMENTS_BASE_URL: `http://127.0.0.1:${payments.address().port}`,
        TSIX_PAYMENTS_READ_TOKEN: fixtureToken,
      },
    }));
    assert.equal(client.getProtocolEra(), era);
    const { tools } = await client.listTools();
    assert.deepEqual(tools.map(({ name, annotations }) => [name, annotations.readOnlyHint]), [
      ["get_payment_status", true],
    ]);

    const call = (intent_id, options) => client.callTool({ name: "get_payment_status", arguments: { intent_id } }, options);
    const status = await call("pi_waiting");
    assert.ok(!status.isError, JSON.stringify({ status, paths: requests.map(([, path]) => path) }));
    assert.deepEqual(status.structuredContent, { intent_id: "pi_waiting", status: "requires_payment" });
    assert.deepEqual(JSON.parse(status.content[0].text), status.structuredContent);

    const unavailable = await call("pi_unavailable");
    assert.equal(unavailable.isError, true);
    assert.equal(unavailable.content[0].text, "This Payments deployment does not provide intent status.");

    const invalid = await call("bad id");
    assert.equal(invalid.isError, true);
    assert.deepEqual(requests, [
      ["GET", "/v1/payment_intents/pi_waiting", `Bearer ${fixtureToken}`],
      ["GET", "/v1/payment_intents/pi_unavailable", `Bearer ${fixtureToken}`],
    ]);

    const cancel = new AbortController();
    const started = once(slowRequest, "started");
    const pending = assert.rejects(call("pi_slow", { signal: cancel.signal }));
    await started;
    const closed = once(slowRequest, "closed", { signal: AbortSignal.timeout(3_000) });
    cancel.abort();
    await Promise.all([pending, closed]);
  });
}

async function agentKey() {
  const { privateKey } = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
  return Buffer.from(await crypto.subtle.exportKey("pkcs8", privateKey)).toString("base64");
}

test("stdio rejects an unusable agent request key without printing it", async () => {
  const bad = "bm90LWEta2V5";
  await assert.rejects(promisify(execFile)(process.execPath, [entry], {
    env: {
      TSIX_AGENT_CONTROL_BASE_URL: "http://127.0.0.1:8081",
      TSIX_AGENT_ORGANIZATION_ID: "acme",
      TSIX_AGENT_ID: "worker",
      TSIX_AGENT_REQUEST_KEY: bad,
    },
    timeout: 5_000,
  }), (error) => {
    assert.equal(error.code, 1);
    assert.match(error.stderr, /Set TSIX_AGENT_REQUEST_KEY/);
    assert.ok(!error.stderr.includes(bad));
    return true;
  });
});

test("stdio exposes get_budget with only agent credentials", { timeout: 15_000 }, async (t) => {
  const requests = [];
  const agentControl = createServer((request, response) => {
    requests.push([request.method, request.url, Boolean(request.headers["x-tsix-signature"])]);
    response.setHeader("Content-Type", "application/json");
    if (requests.length > 1) {
      response.statusCode = 503;
      response.end(JSON.stringify({ message: fixtureToken }));
      return;
    }
    response.end(JSON.stringify({
      organization_id: "acme", agent_id: "worker", as_of_slot: "412000017",
      limits: [
        { mint: "So11111111111111111111111111111111111111112", limit: "5000000", remaining: "1250000", settled: "3750000", unresolved: "0", window_slots: "216000" },
        { mint: "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB", limit: "18446744073709551615", remaining: "0", settled: "18446744073709551615", unresolved: "0", window_slots: null },
      ],
    }));
  }).listen(0, "127.0.0.1");
  t.after(() => agentControl.close());
  await once(agentControl, "listening");

  const client = new Client({ name: "tsix-stdio-test", version: "1.0.0" });
  t.after(() => client.close());
  await client.connect(new StdioClientTransport({
    command: process.execPath,
    args: [entry],
    env: {
      TSIX_AGENT_CONTROL_BASE_URL: `http://127.0.0.1:${agentControl.address().port}`,
      TSIX_AGENT_ORGANIZATION_ID: "acme",
      TSIX_AGENT_ID: "worker",
      TSIX_AGENT_REQUEST_KEY: await agentKey(),
    },
  }));
  const { tools } = await client.listTools();
  assert.deepEqual(tools.map(({ name, annotations }) => [name, annotations.readOnlyHint]), [["get_budget", true]]);

  const budget = await client.callTool({ name: "get_budget", arguments: {} });
  assert.ok(!budget.isError, JSON.stringify(budget));
  assert.deepEqual(budget.structuredContent, {
    organization_id: "acme", agent_id: "worker", as_of_slot: "412000017",
    limits: [
      { mint: "So11111111111111111111111111111111111111112", limit: "5000000", remaining: "1250000", settled: "3750000", unresolved: "0", window_slots: "216000" },
      { mint: "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB", limit: "18446744073709551615", remaining: "0", settled: "18446744073709551615", unresolved: "0", window_slots: null },
    ],
  });
  assert.deepEqual(JSON.parse(budget.content[0].text), budget.structuredContent);

  const unavailable = await client.callTool({ name: "get_budget", arguments: {} });
  assert.equal(unavailable.isError, true);
  assert.equal(unavailable.content[0].text, "Agent Control budget data is unavailable.");

  const widened = await client.callTool({ name: "get_budget", arguments: { agent_id: "other" } });
  assert.equal(widened.isError, true);
  assert.deepEqual(requests, [
    ["GET", "/v1/organizations/acme/agents/worker/budget", true],
    ["GET", "/v1/organizations/acme/agents/worker/budget", true],
  ]);
});