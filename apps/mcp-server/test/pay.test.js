import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { createServer as createHttpServer } from "node:http";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { serve } from "@hono/node-server";
import {
  Client,
  StreamableHTTPClientTransport,
  discoverOAuthProtectedResourceMetadata,
  extractWWWAuthenticateParams,
} from "@modelcontextprotocol/client";
import { StdioClientTransport } from "@modelcontextprotocol/client/stdio";
import { SignJWT, exportJWK, generateKeyPair } from "jose";
import { createHttpApp } from "../src/http-app.js";

const stdioEntry = fileURLToPath(new URL("../src/stdio.js", import.meta.url));
const httpEntry = fileURLToPath(new URL("../src/http.js", import.meta.url));
const issuer = "https://auth.tsix.test";

const VALID_MINT = "So11111111111111111111111111111111111111112";
const VALID_DEST = "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB";
const VALID_SIG = "5VERv8NMvzbJMEkV8xnrLkEaWRtSz9CosKDYjCJjBRnbJLgp8uirBgmQpjKhoR4tjF3ZpRzrFmBV6UjKdiSZkQUW";

const VALID_PAY_ARGS = {
  idempotency_key: "idem_pay_001",
  amount: "1000000",
  mint: VALID_MINT,
  network: "solana-devnet",
  destination: VALID_DEST,
};

async function listen(t, server) {
  server.listen(0, "127.0.0.1");
  t.after(() => server.close());
  await once(server, "listening");
  return `http://127.0.0.1:${server.address().port}`;
}

async function generateAgentKeyBase64() {
  const { privateKey } = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
  return Buffer.from(await crypto.subtle.exportKey("pkcs8", privateKey)).toString("base64");
}

function readBody(request) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    request.on("data", (chunk) => chunks.push(chunk));
    request.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    request.on("error", reject);
  });
}

async function startPayHttpStack(t, { enablePay = true, payTimeoutMs = 5_000, handler } = {}) {
  const signing = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(signing.publicKey), kid: "pay-key", alg: "RS256", use: "sig" };
  const jwksUrl = new URL("/jwks.json", await listen(t, createHttpServer((_req, res) => {
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify({ keys: [jwk] }));
  })));

  const requests = [];
  const agentControlUrl = await listen(t, createHttpServer(async (request, response) => {
    const rawBody = await readBody(request);
    const parsedBody = rawBody ? JSON.parse(rawBody) : undefined;
    requests.push({
      method: request.method,
      url: request.url,
      headers: request.headers,
      body: parsedBody,
    });
    if (handler) {
      await handler(request, response, parsedBody);
      return;
    }
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify({
      outcome: "submitted",
      execution_id: "exec_01",
      signature: VALID_SIG,
    }));
  }));

  const keyPair = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  const agent = {
    baseUrl: agentControlUrl,
    organizationId: "acme",
    agentId: "worker",
    privateKey: keyPair.privateKey,
  };

  let app;
  const mcp = serve({ fetch: (req) => app.fetch(req), hostname: "127.0.0.1", port: 0 });
  t.after(() => mcp.close());
  await once(mcp, "listening");
  const resourceUrl = new URL(`http://127.0.0.1:${mcp.address().port}/mcp`);
  const built = createHttpApp({
    resourceUrl,
    issuer,
    jwksUrl,
    agent,
    merchantKeyReads: false,
    enablePay,
    payTimeoutMs,
  });
  app = built.app;
  t.after(() => built.close());

  const sign = ({ scope = "payments:write budget:read", subject = "acme/worker" } = {}) =>
    new SignJWT({ scope })
      .setProtectedHeader({ alg: "RS256", kid: "pay-key" })
      .setIssuer(issuer)
      .setAudience(resourceUrl.href)
      .setSubject(subject)
      .setIssuedAt()
      .setExpirationTime("5m")
      .sign(signing.privateKey);

  const connect = async (accessToken) => {
    const client = new Client({ name: "tsix-pay-test", version: "1.0.0" });
    t.after(() => client.close());
    await client.connect(new StreamableHTTPClientTransport(resourceUrl, {
      authProvider: { token: async () => accessToken },
    }));
    return client;
  };

  return { resourceUrl, resourceMetadataUrl: built.resourceMetadataUrl, sign, connect, requests };
}

test("stdio and http reject TSIX_MCP_ENABLE_PAY=1 without agent credentials", async () => {
  await assert.rejects(promisify(execFile)(process.execPath, [stdioEntry], {
    env: { TSIX_MCP_ENABLE_PAY: "1" },
    timeout: 5_000,
  }), (error) => {
    assert.equal(error.code, 1);
    assert.match(error.stderr, /TSIX_AGENT_\*/);
    return true;
  });

  await assert.rejects(promisify(execFile)(process.execPath, [httpEntry], {
    env: {
      TSIX_MCP_RESOURCE_URL: "http://127.0.0.1:8787/mcp",
      TSIX_MCP_OAUTH_ISSUER: issuer,
      TSIX_MCP_OAUTH_JWKS_URL: "https://auth.tsix.test/jwks.json",
      TSIX_MCP_ENABLE_PAY: "1",
    },
    timeout: 5_000,
  }), (error) => {
    assert.equal(error.code, 1);
    assert.match(error.stderr, /TSIX_AGENT_\*/);
    return true;
  });
});

test("pay tool is hidden and refused when opt-in is not enabled on HTTP", { timeout: 15_000 }, async (t) => {
  const { resourceUrl, resourceMetadataUrl, sign, connect, requests } = await startPayHttpStack(t, { enablePay: false });
  const metadata = await discoverOAuthProtectedResourceMetadata(resourceUrl, { resourceMetadataUrl });
  assert.deepEqual(metadata.scopes_supported, ["payments:read", "budget:read"]);

  const client = await connect(await sign());
  const { tools } = await client.listTools();
  assert.deepEqual(tools.map(({ name }) => name), ["get_budget"]);

  const result = await client.callTool({ name: "pay", arguments: VALID_PAY_ARGS }).catch((err) => err);
  assert.ok(result instanceof Error || result.isError, "pay must be rejected when disabled");
  assert.deepEqual(requests, []);
});

test("pay tool is hidden on stdio unless TSIX_MCP_ENABLE_PAY=1", { timeout: 15_000 }, async (t) => {
  const client = new Client({ name: "tsix-stdio-pay-off", version: "1.0.0" });
  t.after(() => client.close());
  await client.connect(new StdioClientTransport({
    command: process.execPath,
    args: [stdioEntry],
    env: {
      TSIX_AGENT_CONTROL_BASE_URL: "http://127.0.0.1:8081",
      TSIX_AGENT_ORGANIZATION_ID: "acme",
      TSIX_AGENT_ID: "worker",
      TSIX_AGENT_REQUEST_KEY: await generateAgentKeyBase64(),
      TSIX_MCP_ENABLE_PAY: "true",
    },
  }));
  const { tools } = await client.listTools();
  assert.deepEqual(tools.map(({ name }) => name), ["get_budget"]);
});

test("HTTP pay requires payments:write scope and matching agent subject", { timeout: 15_000 }, async (t) => {
  const { resourceUrl, resourceMetadataUrl, sign, connect, requests } = await startPayHttpStack(t, { enablePay: true });
  const metadata = await discoverOAuthProtectedResourceMetadata(resourceUrl, { resourceMetadataUrl });
  assert.deepEqual(metadata.scopes_supported, ["payments:read", "budget:read", "payments:write"]);

  const unscopedToken = await sign({ scope: "budget:read", subject: "acme/worker" });
  const unscopedClient = await connect(unscopedToken);
  const { tools } = await unscopedClient.listTools();
  const payTool = tools.find((tool) => tool.name === "pay");
  assert.ok(payTool, "pay should be listed for matching agent subject");
  assert.equal(payTool.annotations.readOnlyHint, false);
  assert.equal(payTool.annotations.destructiveHint, true);
  assert.equal(payTool.annotations.idempotentHint, true);

  await assert.rejects(
    unscopedClient.callTool({ name: "pay", arguments: VALID_PAY_ARGS }),
    (error) => {
      assert.equal(error.name, "InsufficientScopeError");
      assert.equal(error.requiredScope, "payments:write");
      return true;
    },
  );

  const response = await fetch(resourceUrl, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${unscopedToken}`,
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
    },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "tools/call",
      params: { name: "pay", arguments: VALID_PAY_ARGS },
    }),
  });
  assert.equal(response.status, 403);
  const challenge = extractWWWAuthenticateParams(response);
  assert.equal(challenge.error, "insufficient_scope");
  assert.equal(challenge.scope, "payments:write");

  const strangerClient = await connect(await sign({ scope: "payments:write", subject: "other/worker" }));
  const strangerTools = await strangerClient.listTools().catch(() => ({ tools: [] }));
  assert.deepEqual(strangerTools.tools.map(({ name }) => name), []);
  assert.deepEqual(requests, []);
});

test("pay rejects raw transactions, float amounts, symbol mints, mainnet, and policy fields", { timeout: 15_000 }, async (t) => {
  const { sign, connect, requests } = await startPayHttpStack(t, { enablePay: true });
  const client = await connect(await sign());

  const invalidCases = [
    ["raw transaction field", { ...VALID_PAY_ARGS, transaction: "AQIDBA==" }],
    ["policy widening field", { ...VALID_PAY_ARGS, limit: "999999999" }],
    ["float amount string", { ...VALID_PAY_ARGS, amount: "10.5" }],
    ["numeric amount", { ...VALID_PAY_ARGS, amount: 1000 }],
    ["zero amount", { ...VALID_PAY_ARGS, amount: "0" }],
    ["leading zero amount", { ...VALID_PAY_ARGS, amount: "0100" }],
    ["u64 overflow amount", { ...VALID_PAY_ARGS, amount: "18446744073709551616" }],
    ["symbol-only mint", { ...VALID_PAY_ARGS, mint: "USDC" }],
    ["invalid destination", { ...VALID_PAY_ARGS, destination: "not-a-pubkey" }],
    ["mainnet-beta network", { ...VALID_PAY_ARGS, network: "solana-mainnet" }],
    ["mainnet string", { ...VALID_PAY_ARGS, network: "mainnet" }],
    ["empty idempotency key", { ...VALID_PAY_ARGS, idempotency_key: "" }],
    ["whitespace idempotency key", { ...VALID_PAY_ARGS, idempotency_key: "bad key" }],
  ];

  for (const [label, args] of invalidCases) {
    const result = await client.callTool({ name: "pay", arguments: args });
    assert.equal(result.isError, true, `expected rejection for ${label}`);
  }
  assert.deepEqual(requests, [], "no invalid pay call should reach Agent Control");
});

test("pay returns submitted receipt with signed Ed25519 headers and Idempotency-Key", { timeout: 15_000 }, async (t) => {
  const { sign, connect, requests } = await startPayHttpStack(t, { enablePay: true });
  const client = await connect(await sign());

  const result = await client.callTool({ name: "pay", arguments: VALID_PAY_ARGS });
  assert.ok(!result.isError, JSON.stringify(result));
  assert.deepEqual(result.structuredContent, {
    outcome: "submitted",
    execution_id: "exec_01",
    signature: VALID_SIG,
  });
  assert.deepEqual(JSON.parse(result.content[0].text), result.structuredContent);

  assert.equal(requests.length, 1);
  assert.equal(requests[0].method, "POST");
  assert.equal(requests[0].url, "/v1/organizations/acme/agents/worker/executions");
  assert.equal(requests[0].headers["idempotency-key"], "idem_pay_001");
  assert.ok(requests[0].headers["x-tsix-timestamp"]);
  assert.ok(requests[0].headers["x-tsix-nonce"]);
  assert.ok(requests[0].headers["x-tsix-signature"]);
  assert.equal(requests[0].headers.authorization, undefined);
  assert.deepEqual(requests[0].body, {
    amount: "1000000",
    mint: VALID_MINT,
    network: "solana-devnet",
    destination: VALID_DEST,
  });
});

test("pay returns requires_approval handoff and succeeds on retry with approval_id", { timeout: 15_000 }, async (t) => {
  const { sign, connect, requests } = await startPayHttpStack(t, {
    enablePay: true,
    handler: (_req, res, body) => {
      res.setHeader("Content-Type", "application/json");
      if (!body.approval_id) {
        res.statusCode = 202;
        res.end(JSON.stringify({
          outcome: "requires_approval",
          approval_id: "appr_123",
          approval_url: "https://approvals.tsix.test/approve?token=magic_123",
          expires_at: "2026-12-15T00:00:00Z",
          execution_id: "exec_wait_01",
          internal_secret: "must-not-leak",
        }));
        return;
      }
      res.statusCode = 200;
      res.end(JSON.stringify({
        outcome: "confirmed",
        execution_id: "exec_wait_01",
        signature: VALID_SIG,
      }));
    },
  });

  const client = await connect(await sign());
  const pending = await client.callTool({ name: "pay", arguments: VALID_PAY_ARGS });
  assert.ok(!pending.isError, JSON.stringify(pending));
  assert.equal(pending.structuredContent.outcome, "requires_approval");
  assert.equal(pending.structuredContent.approval_id, "appr_123");
  assert.equal(pending.structuredContent.approval_url, "https://approvals.tsix.test/approve?token=magic_123");
  assert.equal(pending.structuredContent.expires_at, "2026-12-15T00:00:00Z");
  assert.equal(pending.structuredContent.execution_id, "exec_wait_01");
  assert.ok(!pending.content[0].text.includes("must-not-leak"));

  const confirmed = await client.callTool({
    name: "pay",
    arguments: { ...VALID_PAY_ARGS, approval_id: "appr_123" },
  });
  assert.ok(!confirmed.isError, JSON.stringify(confirmed));
  assert.deepEqual(confirmed.structuredContent, {
    outcome: "confirmed",
    execution_id: "exec_wait_01",
    signature: VALID_SIG,
  });
  assert.equal(requests.length, 2);
  assert.equal(requests[1].body.approval_id, "appr_123");
  assert.equal(requests[1].headers["idempotency-key"], VALID_PAY_ARGS.idempotency_key);
});

test("pay returns unresolved on network timeout and upstream unresolved without failing", { timeout: 15_000 }, async (t) => {
  let attempt = 0;
  const { sign, connect } = await startPayHttpStack(t, {
    enablePay: true,
    payTimeoutMs: 150,
    handler: async (_req, res) => {
      attempt += 1;
      if (attempt === 1) {
        // Hold connection open past timeout
        await new Promise((resolve) => setTimeout(resolve, 600));
        if (!res.writableEnded) res.end();
        return;
      }
      res.setHeader("Content-Type", "application/json");
      res.statusCode = 200;
      res.end(JSON.stringify({ outcome: "unresolved", execution_id: "exec_ambig_02" }));
    },
  });

  const client = await connect(await sign());
  const timedOut = await client.callTool({ name: "pay", arguments: VALID_PAY_ARGS });
  assert.ok(!timedOut.isError, JSON.stringify(timedOut));
  assert.equal(timedOut.structuredContent.outcome, "unresolved");
  assert.equal(timedOut.structuredContent.idempotency_key, VALID_PAY_ARGS.idempotency_key);
  assert.match(timedOut.structuredContent.guidance, /Do not retry with a new idempotency_key/);

  const upstreamUnresolved = await client.callTool({ name: "pay", arguments: VALID_PAY_ARGS });
  assert.ok(!upstreamUnresolved.isError, JSON.stringify(upstreamUnresolved));
  assert.equal(upstreamUnresolved.structuredContent.outcome, "unresolved");
  assert.equal(upstreamUnresolved.structuredContent.execution_id, "exec_ambig_02");
  assert.match(upstreamUnresolved.structuredContent.guidance, /Do not retry with a new idempotency_key/);
});

test("pay maps denied outcomes and upstream errors to fixed safe messages without leaking secrets", { timeout: 15_000 }, async (t) => {
  const secretLeak = "sk_live_super_secret_internal_trace";
  let mode = "denied";
  const { sign, connect } = await startPayHttpStack(t, {
    enablePay: true,
    handler: (_req, res) => {
      res.setHeader("Content-Type", "application/json");
      if (mode === "denied") {
        res.statusCode = 200;
        res.end(JSON.stringify({ outcome: "denied", reason: secretLeak }));
        return;
      }
      if (mode === "unauthorized") {
        res.statusCode = 401;
        res.end(JSON.stringify({ error: secretLeak }));
        return;
      }
      res.statusCode = 403;
      res.end(JSON.stringify({ error: secretLeak }));
    },
  });

  const client = await connect(await sign());

  const denied = await client.callTool({ name: "pay", arguments: VALID_PAY_ARGS });
  assert.equal(denied.isError, true);
  assert.equal(denied.content[0].text, "Payment was denied by Agent Control policy.");
  assert.ok(!denied.content[0].text.includes(secretLeak));

  mode = "unauthorized";
  const unauth = await client.callTool({ name: "pay", arguments: VALID_PAY_ARGS });
  assert.equal(unauth.isError, true);
  assert.equal(unauth.content[0].text, "Agent Control rejected the agent credential.");
  assert.ok(!unauth.content[0].text.includes(secretLeak));

  mode = "forbidden";
  const forbidden = await client.callTool({ name: "pay", arguments: VALID_PAY_ARGS });
  assert.equal(forbidden.isError, true);
  assert.equal(forbidden.content[0].text, "Payment was denied by Agent Control policy.");
  assert.ok(!forbidden.content[0].text.includes(secretLeak));
});

test("stdio exposes pay when TSIX_MCP_ENABLE_PAY=1 and executes payment", { timeout: 15_000 }, async (t) => {
  const agentControlUrl = await listen(t, createHttpServer(async (_req, res) => {
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify({
      outcome: "submitted",
      execution_id: "exec_stdio_01",
      signature: VALID_SIG,
    }));
  }));

  const client = new Client({ name: "tsix-stdio-pay-on", version: "1.0.0" });
  t.after(() => client.close());
  await client.connect(new StdioClientTransport({
    command: process.execPath,
    args: [stdioEntry],
    env: {
      TSIX_AGENT_CONTROL_BASE_URL: agentControlUrl,
      TSIX_AGENT_ORGANIZATION_ID: "acme",
      TSIX_AGENT_ID: "worker",
      TSIX_AGENT_REQUEST_KEY: await generateAgentKeyBase64(),
      TSIX_MCP_ENABLE_PAY: "1",
    },
  }));

  const { tools } = await client.listTools();
  assert.deepEqual(tools.map(({ name }) => name), ["get_budget", "pay"]);

  const receipt = await client.callTool({
    name: "pay",
    arguments: { ...VALID_PAY_ARGS, network: "solana-localnet" },
  });
  assert.ok(!receipt.isError, JSON.stringify(receipt));
  assert.deepEqual(receipt.structuredContent, {
    outcome: "submitted",
    execution_id: "exec_stdio_01",
    signature: VALID_SIG,
  });
});
