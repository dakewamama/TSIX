import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { once } from "node:events";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { serve } from "@hono/node-server";
import {
  Client, StreamableHTTPClientTransport, UnauthorizedError, discoverOAuthProtectedResourceMetadata,
  extractWWWAuthenticateParams,
} from "@modelcontextprotocol/client";
import { SignJWT, exportJWK, generateKeyPair } from "jose";
import { createHttpApp } from "../src/http-app.js";

const entry = fileURLToPath(new URL("../src/http.js", import.meta.url));
const issuer = "https://auth.tsix.test";
const merchantKey = "payment-read-test-fixture";

async function listen(t, server) {
  server.listen(0, "127.0.0.1");
  t.after(() => server.close());
  await once(server, "listening");
  return `http://127.0.0.1:${server.address().port}`;
}

async function startStack(t, { merchantKeyReads = true, withAgent = false } = {}) {
  const signing = await generateKeyPair("RS256");
  const stranger = await generateKeyPair("RS256");
  const jwk = { ...await exportJWK(signing.publicKey), kid: "test-key", alg: "RS256", use: "sig" };
  const jwksUrl = new URL("/jwks.json", await listen(t, createServer((request, response) => {
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify({ keys: [jwk] }));
  })));

  const paymentRequests = [];
  const baseUrl = await listen(t, createServer((request, response) => {
    paymentRequests.push([request.url, request.headers.authorization]);
    response.setHeader("Content-Type", "application/json");
    if (request.url === "/v1/payment_intents/pi_waiting") {
      response.end(JSON.stringify({ intent: { intent_id: "pi_waiting" }, status: "requires_payment" }));
      return;
    }
    response.statusCode = 404;
    response.end("{}");
  }));

  const budgetRequests = [];
  const agentControlUrl = await listen(t, createServer((request, response) => {
    budgetRequests.push([request.method, request.url, Boolean(request.headers["x-tsix-signature"]), request.headers.authorization]);
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify({
      organization_id: "acme", agent_id: "worker", as_of_slot: "77",
      limits: [{ mint: "So11111111111111111111111111111111111111112", limit: "900", remaining: "400", settled: "500", unresolved: "0", window_slots: "9000" }],
    }));
  }));
  const agent = withAgent ? {
    baseUrl: agentControlUrl, organizationId: "acme", agentId: "worker",
    privateKey: (await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"])).privateKey,
  } : undefined;

  let app;
  const mcp = serve({ fetch: (request) => app.fetch(request), hostname: "127.0.0.1", port: 0 });
  t.after(() => mcp.close());
  await once(mcp, "listening");
  const resourceUrl = new URL(`http://127.0.0.1:${mcp.address().port}/mcp`);
  const built = createHttpApp({ resourceUrl, issuer, jwksUrl, baseUrl, token: merchantKey, merchantKeyReads, agent });
  app = built.app;
  t.after(() => built.close());

  const sign = ({ audience = resourceUrl.href, iss = issuer, scope = "payments:read", expires = "5m", key = signing.privateKey, subject = "agent_test" } = {}) =>
    new SignJWT(scope === undefined ? {} : { scope })
      .setProtectedHeader({ alg: "RS256", kid: "test-key" })
      .setIssuer(iss)
      .setAudience(audience)
      .setSubject(subject)
      .setIssuedAt()
      .setExpirationTime(expires)
      .sign(key);

  const connect = async (accessToken, era = "modern") => {
    const client = new Client({ name: "tsix-http-test", version: "1.0.0" }, {
      versionNegotiation: { mode: era === "legacy" ? "legacy" : { pin: "2026-07-28" } },
    });
    t.after(() => client.close());
    const authProvider = { token: async () => accessToken };
    await client.connect(new StreamableHTTPClientTransport(resourceUrl, accessToken === undefined ? {} : { authProvider }));
    return client;
  };

  return { resourceUrl, resourceMetadataUrl: built.resourceMetadataUrl, sign, connect, paymentRequests, budgetRequests, stranger };
}

const unauthorized = (error) => error instanceof UnauthorizedError || error.status === 401;
const callStatus = (client) => client.callTool({ name: "get_payment_status", arguments: { intent_id: "pi_waiting" } });

test("http rejects an insecure JWKS URL before starting", async () => {
  await assert.rejects(promisify(execFile)(process.execPath, [entry], {
    env: {
      TSIX_MCP_RESOURCE_URL: "http://127.0.0.1:8787/mcp",
      TSIX_MCP_OAUTH_ISSUER: issuer,
      TSIX_MCP_OAUTH_JWKS_URL: "http://auth.example/jwks.json",
      TSIX_PAYMENTS_BASE_URL: "http://127.0.0.1:8080",
      TSIX_PAYMENTS_READ_TOKEN: merchantKey,
    },
    timeout: 5_000,
  }), (error) => {
    assert.equal(error.code, 1);
    assert.match(error.stderr, /TSIX_MCP_OAUTH_JWKS_URL/);
    assert.ok(!error.stderr.includes(merchantKey));
    return true;
  });
});

test("http without a token returns 401 pointing at protected resource metadata", { timeout: 15_000 }, async (t) => {
  const { resourceUrl, resourceMetadataUrl, connect } = await startStack(t);
  const response = await fetch(resourceUrl, {
    method: "POST",
    headers: { "Content-Type": "application/json", Accept: "application/json, text/event-stream" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }),
  });
  assert.equal(response.status, 401);
  const challenge = extractWWWAuthenticateParams(response);
  assert.equal(challenge.error, "invalid_token");
  assert.equal(challenge.resourceMetadataUrl?.href, resourceMetadataUrl);
  assert.equal(new URL(resourceMetadataUrl).pathname, "/.well-known/oauth-protected-resource/mcp");

  const metadata = await discoverOAuthProtectedResourceMetadata(resourceUrl, { resourceMetadataUrl });
  assert.equal(metadata.resource, resourceUrl.href);
  assert.deepEqual(metadata.authorization_servers, [issuer]);
  assert.deepEqual(metadata.scopes_supported, ["payments:read", "budget:read"]);

  await assert.rejects(async () => (await connect()).listTools(), unauthorized);
});

test("http answers a browser preflight from a loopback origin before the bearer gate", { timeout: 15_000 }, async (t) => {
  const { resourceUrl, sign } = await startStack(t);
  const origin = "http://localhost:6274";
  const preflight = await fetch(resourceUrl, {
    method: "OPTIONS",
    headers: { Origin: origin, "Access-Control-Request-Method": "POST", "Access-Control-Request-Headers": "authorization,content-type,mcp-protocol-version" },
  });
  assert.equal(preflight.status, 204);
  assert.equal(preflight.headers.get("access-control-allow-origin"), origin);
  assert.match(preflight.headers.get("access-control-allow-methods"), /\bPOST\b/);
  for (const header of ["authorization", "content-type", "mcp-protocol-version"]) {
    assert.ok(preflight.headers.get("access-control-allow-headers").toLowerCase().split(",").includes(header), header);
  }

  const body = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" });
  const headers = { Origin: origin, "Content-Type": "application/json", Accept: "application/json, text/event-stream" };
  const challenged = await fetch(resourceUrl, { method: "POST", headers, body });
  assert.equal(challenged.status, 401);
  assert.equal(challenged.headers.get("access-control-allow-origin"), origin);
  assert.match(challenged.headers.get("access-control-expose-headers"), /WWW-Authenticate/i);

  const initialize = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "browser", version: "0" } } });
  const allowed = await fetch(resourceUrl, { method: "POST", headers: { ...headers, Authorization: `Bearer ${await sign()}` }, body: initialize });
  assert.equal(allowed.status, 200);
  assert.equal(allowed.headers.get("access-control-allow-origin"), origin);
});

test("http refuses a preflight from a non-loopback origin", { timeout: 15_000 }, async (t) => {
  const { resourceUrl } = await startStack(t);
  const preflight = await fetch(resourceUrl, {
    method: "OPTIONS",
    headers: { Origin: "https://evil.example", "Access-Control-Request-Method": "POST", "Access-Control-Request-Headers": "authorization" },
  });
  assert.equal(preflight.status, 403);
  assert.equal(preflight.headers.get("access-control-allow-origin"), null);
});

test("http rejects tokens with the wrong audience, issuer, signer or expiry", { timeout: 15_000 }, async (t) => {
  const { sign, connect, paymentRequests, stranger } = await startStack(t);
  const cases = {
    audience: await sign({ audience: "https://other.tsix.test/mcp" }),
    issuer: await sign({ iss: "https://evil.tsix.test" }),
    signer: await sign({ key: stranger.privateKey }),
    expiry: await sign({ expires: Math.floor(Date.now() / 1000) - 120 }),
  };
  for (const [name, token] of Object.entries(cases)) {
    await assert.rejects(async () => (await connect(token)).listTools(), unauthorized, name);
  }
  assert.deepEqual(paymentRequests, []);
});

test("http refuses get_payment_status without payments:read", { timeout: 15_000 }, async (t) => {
  const { resourceUrl, resourceMetadataUrl, sign, connect, paymentRequests } = await startStack(t);
  const token = await sign({ scope: "payments:execute" });
  const client = await connect(token);
  const { tools } = await client.listTools();
  assert.deepEqual(tools.map(({ name }) => name), ["get_payment_status"]);
  await assert.rejects(callStatus(client), (error) => {
    assert.equal(error.name, "InsufficientScopeError");
    assert.equal(error.requiredScope, "payments:read");
    assert.equal(error.resourceMetadataUrl?.href, resourceMetadataUrl);
    return true;
  });

  const response = await fetch(resourceUrl, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
    },
    body: JSON.stringify({
      jsonrpc: "2.0", id: 1, method: "tools/call",
      params: { name: "get_payment_status", arguments: { intent_id: "pi_waiting" } },
    }),
  });
  assert.equal(response.status, 403);
  const challenge = extractWWWAuthenticateParams(response);
  assert.equal(challenge.error, "insufficient_scope");
  assert.equal(challenge.scope, "payments:read");
  assert.deepEqual(paymentRequests, []);
});

for (const era of ["legacy", "modern"]) {
  test(`http serves get_payment_status to a ${era} client with payments:read`, { timeout: 15_000 }, async (t) => {
    const { sign, connect, paymentRequests } = await startStack(t);
    const token = await sign();
    const client = await connect(token, era);
    assert.equal(client.getProtocolEra(), era);
    const status = await callStatus(client);
    assert.ok(!status.isError, JSON.stringify(status));
    assert.deepEqual(status.structuredContent, { intent_id: "pi_waiting", status: "requires_payment" });
    assert.deepEqual(paymentRequests, [["/v1/payment_intents/pi_waiting", `Bearer ${merchantKey}`]]);
  });
}

test("http without the merchant key opt-in registers no tool and rejects a call", { timeout: 15_000 }, async (t) => {
  const { sign, connect, paymentRequests } = await startStack(t, { merchantKeyReads: false });
  const client = await connect(await sign());
  const listed = await client.listTools().catch(() => ({ tools: [] }));
  assert.deepEqual(listed.tools.map(({ name }) => name), []);
  const result = await callStatus(client).catch((error) => error);
  assert.ok(result instanceof Error || result.isError, "call must be rejected");
  assert.deepEqual(paymentRequests, []);
});

test("http starts without a merchant key unless the opt-in is exactly enabled", { timeout: 15_000 }, async (t) => {
  const env = {
    TSIX_MCP_RESOURCE_URL: "http://127.0.0.1:8787/mcp",
    TSIX_MCP_OAUTH_ISSUER: issuer,
    TSIX_MCP_OAUTH_JWKS_URL: "https://auth.tsix.test/jwks.json",
    TSIX_MCP_PORT: "0",
  };
  const child = spawn(process.execPath, [entry], { env: { ...env, TSIX_MCP_HTTP_MERCHANT_KEY_READS: "true" } });
  t.after(() => child.kill());
  let stderr = "";
  child.stderr.on("data", (chunk) => { stderr += chunk; });
  await new Promise((resolve) => { const timer = setInterval(() => { if (stderr.includes("listening")) { clearInterval(timer); resolve(); } }, 50); });
  child.kill();

  await assert.rejects(promisify(execFile)(process.execPath, [entry], {
    env: { ...env, TSIX_MCP_HTTP_MERCHANT_KEY_READS: "enabled" }, timeout: 5_000,
  }), (error) => {
    assert.equal(error.code, 1);
    assert.match(error.stderr, /TSIX_PAYMENTS_BASE_URL/);
    return true;
  });
});

const callBudget = (client) => client.callTool({ name: "get_budget", arguments: {} });

for (const era of ["legacy", "modern"]) {
  test(`http serves get_budget to a ${era} client whose token names the configured agent`, { timeout: 15_000 }, async (t) => {
    const { sign, connect, budgetRequests } = await startStack(t, { merchantKeyReads: false, withAgent: true });
    const client = await connect(await sign({ scope: "budget:read", subject: "acme/worker" }), era);
    const { tools } = await client.listTools();
    assert.deepEqual(tools.map(({ name, annotations }) => [name, annotations.readOnlyHint]), [["get_budget", true]]);
    const budget = await callBudget(client);
    assert.ok(!budget.isError, JSON.stringify(budget));
    assert.deepEqual(budget.structuredContent, {
      organization_id: "acme", agent_id: "worker", as_of_slot: "77",
      limits: [{ mint: "So11111111111111111111111111111111111111112", limit: "900", remaining: "400", settled: "500", unresolved: "0", window_slots: "9000" }],
    });
    assert.deepEqual(budgetRequests, [["GET", "/v1/organizations/acme/agents/worker/budget", true, undefined]]);
  });
}

test("http refuses get_budget without budget:read and hides it from other subjects", { timeout: 15_000 }, async (t) => {
  const { sign, connect, budgetRequests } = await startStack(t, { merchantKeyReads: false, withAgent: true });
  const unscoped = await connect(await sign({ scope: "payments:read", subject: "acme/worker" }));
  await assert.rejects(callBudget(unscoped), (error) => {
    assert.equal(error.name, "InsufficientScopeError");
    assert.equal(error.requiredScope, "budget:read");
    return true;
  });
  const stranger = await connect(await sign({ scope: "budget:read", subject: "other/worker" }));
  const listed = await stranger.listTools().catch(() => ({ tools: [] }));
  assert.deepEqual(listed.tools.map(({ name }) => name), []);
  const result = await callBudget(stranger).catch((error) => error);
  assert.ok(result instanceof Error || result.isError, "call must be rejected");
  assert.deepEqual(budgetRequests, []);
});