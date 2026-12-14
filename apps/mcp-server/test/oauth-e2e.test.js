import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { once } from "node:events";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import { serve } from "@hono/node-server";
import {
  Client,
  StreamableHTTPClientTransport,
  UnauthorizedError,
  discoverAuthorizationServerMetadata,
  discoverOAuthProtectedResourceMetadata,
  extractWWWAuthenticateParams,
} from "@modelcontextprotocol/client";
import { createRemoteJWKSet, decodeProtectedHeader, jwtVerify } from "jose";
import { startDevOAuthServer } from "../src/dev-oauth-server.js";
import { createHttpApp } from "../src/http-app.js";

const devOAuthEntry = fileURLToPath(new URL("../src/dev-oauth-server.js", import.meta.url));
const merchantKey = "oauth-e2e-merchant-key";
const SOL_MINT = "So11111111111111111111111111111111111111112";
const DESTINATION = "11111111111111111111111111111111";
const MOCK_SIGNATURE = "5VERv8NMvzbJMEkV8xnrLkEaWRtSz9CosKDYjCJjBRnbJLgp8uirBgmQpjKhoR4tjF3ZpRzrFmBV6UjKdiSZkQUW";

async function listen(t, server) {
  server.listen(0, "127.0.0.1");
  t.after(() => {
    server.closeIdleConnections?.();
    server.close();
  });
  await once(server, "listening");
  return `http://127.0.0.1:${server.address().port}`;
}

function generatePkce() {
  const codeVerifier = randomBytes(32).toString("base64url");
  const codeChallenge = createHash("sha256").update(codeVerifier, "utf8").digest("base64url");
  return { codeVerifier, codeChallenge };
}

async function authorize({ authorizationEndpoint, clientId, redirectUri, codeChallenge, scope, resource, state }) {
  const url = new URL(authorizationEndpoint);
  url.searchParams.set("response_type", "code");
  url.searchParams.set("client_id", clientId);
  url.searchParams.set("redirect_uri", redirectUri);
  url.searchParams.set("code_challenge", codeChallenge);
  url.searchParams.set("code_challenge_method", "S256");
  if (scope !== undefined) url.searchParams.set("scope", scope);
  if (resource !== undefined) url.searchParams.set("resource", resource);
  if (state !== undefined) url.searchParams.set("state", state);

  const response = await fetch(url, { redirect: "manual" });
  assert.equal(response.status, 302, `expected 302 from /authorize, got ${response.status}`);
  const location = new URL(response.headers.get("location"));
  return {
    code: location.searchParams.get("code"),
    state: location.searchParams.get("state"),
  };
}

async function exchangeToken({ tokenEndpoint, code, clientId, redirectUri, codeVerifier, resource }) {
  const body = new URLSearchParams({
    grant_type: "authorization_code",
    code,
    client_id: clientId,
    redirect_uri: redirectUri,
    code_verifier: codeVerifier,
  });
  if (resource !== undefined) body.set("resource", resource);

  const response = await fetch(tokenEndpoint, {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: body.toString(),
  });
  return { status: response.status, json: await response.json() };
}

async function startE2EStack(t, { enablePay = true, subject = "acme/worker" } = {}) {
  const oauth = await startDevOAuthServer({ subject });
  t.after(() => oauth.close());

  const paymentRequests = [];
  const paymentsBaseUrl = await listen(t, createServer((request, response) => {
    paymentRequests.push([request.method, request.url, request.headers.authorization]);
    response.setHeader("Content-Type", "application/json");
    if (request.url === "/v1/payment_intents/pi_e2e") {
      response.end(JSON.stringify({ intent: { intent_id: "pi_e2e" }, status: "succeeded" }));
      return;
    }
    response.statusCode = 404;
    response.end("{}");
  }));

  const budgetRequests = [];
  const executionRequests = [];
  const agentControlUrl = await listen(t, createServer(async (request, response) => {
    response.setHeader("Content-Type", "application/json");
    if (request.method === "GET" && request.url === "/v1/organizations/acme/agents/worker/budget") {
      budgetRequests.push([request.method, request.url, Boolean(request.headers["x-tsix-signature"])]);
      response.end(JSON.stringify({
        organization_id: "acme",
        agent_id: "worker",
        as_of_slot: "120",
        limits: [{ mint: SOL_MINT, limit: "5000", remaining: "4000", settled: "1000", unresolved: "0", window_slots: "9000" }],
      }));
      return;
    }
    if (request.method === "POST" && request.url === "/v1/organizations/acme/agents/worker/executions") {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const parsed = JSON.parse(Buffer.concat(chunks).toString("utf8"));
      executionRequests.push({
        method: request.method,
        url: request.url,
        signed: Boolean(request.headers["x-tsix-signature"]),
        idempotencyKey: request.headers["idempotency-key"],
        body: parsed,
      });
      response.statusCode = 202;
      response.end(JSON.stringify({
        outcome: "submitted",
        execution_id: "exec_e2e_1",
        signature: MOCK_SIGNATURE,
      }));
      return;
    }
    response.statusCode = 404;
    response.end("{}");
  }));

  const agent = {
    baseUrl: agentControlUrl,
    organizationId: "acme",
    agentId: "worker",
    privateKey: (await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"])).privateKey,
  };

  let app;
  const mcp = serve({ fetch: (request) => app.fetch(request), hostname: "127.0.0.1", port: 0 });
  t.after(() => {
    mcp.closeIdleConnections?.();
    mcp.close();
  });
  await once(mcp, "listening");

  const resourceUrl = new URL(`http://127.0.0.1:${mcp.address().port}/mcp`);
  const built = createHttpApp({
    resourceUrl,
    issuer: oauth.issuer,
    jwksUrl: new URL(oauth.jwksUrl),
    baseUrl: paymentsBaseUrl,
    token: merchantKey,
    merchantKeyReads: true,
    enablePay,
    agent,
  });
  app = built.app;
  t.after(() => built.close());

  const connect = async (accessToken) => {
    const client = new Client({ name: "tsix-oauth-e2e", version: "1.0.0" });
    t.after(() => client.close());
    const authProvider = { token: async () => accessToken };
    await client.connect(new StreamableHTTPClientTransport(resourceUrl, { authProvider }));
    return client;
  };

  return {
    oauth,
    resourceUrl,
    resourceMetadataUrl: built.resourceMetadataUrl,
    paymentRequests,
    budgetRequests,
    executionRequests,
    connect,
  };
}

const unauthorized = (error) => error instanceof UnauthorizedError || error.status === 401;

test("end-to-end OAuth 2.1 PKCE discovery and Streamable HTTP calls to get_payment_status, get_budget, and pay", { timeout: 20_000 }, async (t) => {
  const {
    oauth,
    resourceUrl,
    resourceMetadataUrl,
    paymentRequests,
    budgetRequests,
    executionRequests,
    connect,
  } = await startE2EStack(t);

  // 1. Unauthenticated request returns 401 pointing to protected resource metadata
  const unauth = await fetch(resourceUrl, {
    method: "POST",
    headers: { "Content-Type": "application/json", Accept: "application/json, text/event-stream" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }),
  });
  assert.equal(unauth.status, 401);
  const challenge = extractWWWAuthenticateParams(unauth);
  assert.equal(challenge.error, "invalid_token");
  assert.equal(challenge.resourceMetadataUrl?.href, resourceMetadataUrl);

  // 2. Discover protected resource metadata -> authorization server metadata -> JWKS
  const prm = await discoverOAuthProtectedResourceMetadata(resourceUrl, { resourceMetadataUrl });
  assert.equal(prm.resource, resourceUrl.href);
  assert.deepEqual(prm.authorization_servers, [oauth.issuer]);
  assert.deepEqual(prm.scopes_supported, ["payments:read", "budget:read", "payments:write"]);

  const asMeta = await discoverAuthorizationServerMetadata(prm.authorization_servers[0]);
  assert.ok(asMeta, "authorization server metadata must be discovered");
  assert.equal(asMeta.issuer, oauth.issuer);
  assert.equal(asMeta.authorization_endpoint, oauth.authorizationEndpoint);
  assert.equal(asMeta.token_endpoint, oauth.tokenEndpoint);
  assert.equal(asMeta.jwks_uri, oauth.jwksUrl);
  assert.deepEqual(asMeta.code_challenge_methods_supported, ["S256"]);

  const jwksResponse = await fetch(asMeta.jwks_uri);
  assert.equal(jwksResponse.status, 200);
  const jwksDoc = await jwksResponse.json();
  assert.equal(jwksDoc.keys.length, 1);
  assert.equal(jwksDoc.keys[0].kid, oauth.kid);
  assert.equal(jwksDoc.keys[0].alg, "RS256");

  // 3. Complete PKCE S256 /authorize + /token exchange
  const { codeVerifier, codeChallenge } = generatePkce();
  const clientId = "https://inspector.tsix.test/client.json";
  const redirectUri = "http://127.0.0.1:6274/oauth/callback";
  const state = "csrf-state-e2e";
  const requestedScope = "payments:read budget:read payments:write";

  const authResult = await authorize({
    authorizationEndpoint: asMeta.authorization_endpoint,
    clientId,
    redirectUri,
    codeChallenge,
    scope: requestedScope,
    resource: resourceUrl.href,
    state,
  });
  assert.ok(authResult.code, "authorization code must be returned");
  assert.equal(authResult.state, state);

  const tokenResult = await exchangeToken({
    tokenEndpoint: asMeta.token_endpoint,
    code: authResult.code,
    clientId,
    redirectUri,
    codeVerifier,
    resource: resourceUrl.href,
  });
  assert.equal(tokenResult.status, 200);
  assert.equal(tokenResult.json.token_type, "Bearer");
  assert.equal(tokenResult.json.scope, requestedScope);
  const accessToken = tokenResult.json.access_token;
  assert.equal(typeof accessToken, "string");

  // Verify JWT structure and signature against discovered JWKS
  const header = decodeProtectedHeader(accessToken);
  assert.equal(header.kid, oauth.kid);
  assert.equal(header.alg, "RS256");
  const verified = await jwtVerify(accessToken, createRemoteJWKSet(new URL(asMeta.jwks_uri)), {
    issuer: oauth.issuer,
    audience: resourceUrl.href,
  });
  assert.equal(verified.payload.sub, "acme/worker");
  assert.equal(verified.payload.scope, requestedScope);
  assert.equal(typeof verified.payload.iat, "number");
  assert.equal(typeof verified.payload.exp, "number");

  // 4. Connect over Streamable HTTP and invoke get_payment_status, get_budget, and pay
  const client = await connect(accessToken);
  const { tools } = await client.listTools();
  assert.deepEqual(tools.map((tool) => tool.name).sort(), ["get_budget", "get_payment_status", "pay"]);

  const statusResult = await client.callTool({ name: "get_payment_status", arguments: { intent_id: "pi_e2e" } });
  assert.ok(!statusResult.isError, JSON.stringify(statusResult));
  assert.deepEqual(statusResult.structuredContent, { intent_id: "pi_e2e", status: "succeeded" });

  const budgetResult = await client.callTool({ name: "get_budget", arguments: {} });
  assert.ok(!budgetResult.isError, JSON.stringify(budgetResult));
  assert.equal(budgetResult.structuredContent.organization_id, "acme");
  assert.equal(budgetResult.structuredContent.agent_id, "worker");
  assert.equal(budgetResult.structuredContent.limits[0].remaining, "4000");

  const payResult = await client.callTool({
    name: "pay",
    arguments: {
      idempotency_key: "idem_e2e_1",
      amount: "1000",
      mint: SOL_MINT,
      network: "solana-localnet",
      destination: DESTINATION,
    },
  });
  assert.ok(!payResult.isError, JSON.stringify(payResult));
  assert.deepEqual(payResult.structuredContent, {
    outcome: "submitted",
    execution_id: "exec_e2e_1",
    signature: MOCK_SIGNATURE,
  });

  assert.deepEqual(paymentRequests, [["GET", "/v1/payment_intents/pi_e2e", `Bearer ${merchantKey}`]]);
  assert.deepEqual(budgetRequests, [["GET", "/v1/organizations/acme/agents/worker/budget", true]]);
  assert.equal(executionRequests.length, 1);
  assert.equal(executionRequests[0].signed, true);
  assert.equal(executionRequests[0].idempotencyKey, "idem_e2e_1");
  assert.equal(executionRequests[0].body.amount, "1000");
});

test("OAuth token endpoint rejects wrong PKCE verifier, code replay, and plain challenge fail-closed", { timeout: 15_000 }, async (t) => {
  const oauth = await startDevOAuthServer();
  t.after(() => oauth.close());

  const clientId = "https://inspector.tsix.test/client.json";
  const redirectUri = "http://127.0.0.1:6274/oauth/callback";
  const resource = "http://127.0.0.1:8787/mcp";

  // Reject plain PKCE method
  const plainUrl = new URL(oauth.authorizationEndpoint);
  plainUrl.searchParams.set("response_type", "code");
  plainUrl.searchParams.set("client_id", clientId);
  plainUrl.searchParams.set("redirect_uri", redirectUri);
  plainUrl.searchParams.set("code_challenge", "a".repeat(43));
  plainUrl.searchParams.set("code_challenge_method", "plain");
  const plainResp = await fetch(plainUrl, { redirect: "manual" });
  assert.equal(plainResp.status, 400);
  assert.equal((await plainResp.json()).error, "invalid_request");

  // Wrong PKCE verifier fails closed and burns the single-use code
  const { codeVerifier, codeChallenge } = generatePkce();
  const { code } = await authorize({
    authorizationEndpoint: oauth.authorizationEndpoint,
    clientId,
    redirectUri,
    codeChallenge,
    scope: "payments:read",
    resource,
  });

  const wrongVerifier = randomBytes(32).toString("base64url");
  const badExchange = await exchangeToken({
    tokenEndpoint: oauth.tokenEndpoint,
    code,
    clientId,
    redirectUri,
    codeVerifier: wrongVerifier,
    resource,
  });
  assert.equal(badExchange.status, 400);
  assert.equal(badExchange.json.error, "invalid_grant");
  assert.equal(badExchange.json.access_token, undefined);

  // Replaying the same authorization code with the real verifier still fails closed
  const replay = await exchangeToken({
    tokenEndpoint: oauth.tokenEndpoint,
    code,
    clientId,
    redirectUri,
    codeVerifier,
    resource,
  });
  assert.equal(replay.status, 400);
  assert.equal(replay.json.error, "invalid_grant");
});

test("Streamable HTTP rejects tokens with wrong scope or wrong audience fail-closed", { timeout: 15_000 }, async (t) => {
  const { oauth, resourceUrl, budgetRequests, executionRequests, connect } = await startE2EStack(t);
  const clientId = "https://inspector.tsix.test/client.json";
  const redirectUri = "http://127.0.0.1:6274/oauth/callback";

  // 1. Token scoped only to payments:read cannot call get_budget or pay
  const pkce1 = generatePkce();
  const auth1 = await authorize({
    authorizationEndpoint: oauth.authorizationEndpoint,
    clientId,
    redirectUri,
    codeChallenge: pkce1.codeChallenge,
    scope: "payments:read",
    resource: resourceUrl.href,
  });
  const token1 = await exchangeToken({
    tokenEndpoint: oauth.tokenEndpoint,
    code: auth1.code,
    clientId,
    redirectUri,
    codeVerifier: pkce1.codeVerifier,
    resource: resourceUrl.href,
  });
  assert.equal(token1.status, 200);

  const limitedClient = await connect(token1.json.access_token);
  await assert.rejects(
    limitedClient.callTool({ name: "get_budget", arguments: {} }),
    (error) => error.name === "InsufficientScopeError" && error.requiredScope === "budget:read",
  );
  await assert.rejects(
    limitedClient.callTool({
      name: "pay",
      arguments: {
        idempotency_key: "idem_denied_scope",
        amount: "1000",
        mint: SOL_MINT,
        network: "solana-localnet",
        destination: DESTINATION,
      },
    }),
    (error) => error.name === "InsufficientScopeError" && error.requiredScope === "payments:write",
  );
  assert.deepEqual(budgetRequests, []);
  assert.deepEqual(executionRequests, []);

  // 2. Token issued for a different audience is rejected with 401
  const pkce2 = generatePkce();
  const wrongAudience = "https://other.tsix.test/mcp";
  const auth2 = await authorize({
    authorizationEndpoint: oauth.authorizationEndpoint,
    clientId,
    redirectUri,
    codeChallenge: pkce2.codeChallenge,
    scope: "payments:read budget:read payments:write",
    resource: wrongAudience,
  });
  const token2 = await exchangeToken({
    tokenEndpoint: oauth.tokenEndpoint,
    code: auth2.code,
    clientId,
    redirectUri,
    codeVerifier: pkce2.codeVerifier,
    resource: wrongAudience,
  });
  assert.equal(token2.status, 200);

  await assert.rejects(async () => (await connect(token2.json.access_token)).listTools(), unauthorized);
  assert.deepEqual(budgetRequests, []);
  assert.deepEqual(executionRequests, []);
});

test("dev-oauth-server CLI starts on loopback and serves metadata and JWKS", { timeout: 10_000 }, async (t) => {
  const child = spawn(process.execPath, [devOAuthEntry], {
    env: { ...process.env, TSIX_DEV_OAUTH_PORT: "0" },
  });
  t.after(() => child.kill());

  let stderr = "";
  child.stderr.on("data", (chunk) => {
    stderr += chunk.toString("utf8");
  });

  const issuer = await new Promise((resolveIssuer, rejectIssuer) => {
    const timer = setInterval(() => {
      const match = stderr.match(/listening on (http:\/\/127\.0\.0\.1:\d+)/);
      if (match) {
        clearInterval(timer);
        resolveIssuer(match[1]);
      }
    }, 50);
    child.once("exit", (code) => {
      clearInterval(timer);
      rejectIssuer(new Error(`dev-oauth-server exited early with code ${code}: ${stderr}`));
    });
  });

  const metaResp = await fetch(`${issuer}/.well-known/oauth-authorization-server`);
  assert.equal(metaResp.status, 200);
  const meta = await metaResp.json();
  assert.equal(meta.issuer, issuer);

  const jwksResp = await fetch(meta.jwks_uri);
  assert.equal(jwksResp.status, 200);
  const jwks = await jwksResp.json();
  assert.equal(jwks.keys.length, 1);
});
