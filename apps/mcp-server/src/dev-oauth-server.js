import { createHash, randomBytes, timingSafeEqual } from "node:crypto";
import { once } from "node:events";
import { createServer } from "node:http";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { SignJWT, exportJWK, generateKeyPair } from "jose";

export const DEFAULT_SCOPES = ["payments:read", "budget:read", "payments:write"];
const SUPPORTED_ALGORITHMS = new Set(["RS256", "ES256"]);
const LOOPBACK_HOSTS = new Set(["127.0.0.1", "localhost", "[::1]"]);
const MAX_BODY_BYTES = 16_384;
const MAX_PENDING_CODES = 1024;
const PKCE_CHALLENGE_RE = /^[A-Za-z0-9_-]{43,128}$/;
const PKCE_VERIFIER_RE = /^[A-Za-z0-9._~-]{43,128}$/;

function isValidRedirectUri(value) {
  const url = URL.parse(value ?? "");
  if (!url || url.username || url.password || url.hash) return false;
  return url.protocol === "https:" || (url.protocol === "http:" && LOOPBACK_HOSTS.has(url.hostname));
}

function isValidResource(value) {
  const url = URL.parse(value ?? "");
  return Boolean(url && !url.hash && (url.protocol === "https:" || (url.protocol === "http:" && LOOPBACK_HOSTS.has(url.hostname))));
}

function sha256Base64Url(value) {
  return createHash("sha256").update(value, "utf8").digest("base64url");
}

function safeEqualString(a, b) {
  const bufA = Buffer.from(a, "utf8");
  const bufB = Buffer.from(b, "utf8");
  return bufA.length === bufB.length && timingSafeEqual(bufA, bufB);
}

function sendJson(response, statusCode, payload, extraHeaders = {}) {
  const body = JSON.stringify(payload);
  response.writeHead(statusCode, {
    "Content-Type": "application/json",
    "Cache-Control": "no-store",
    Pragma: "no-cache",
    "Access-Control-Allow-Origin": "*",
    ...extraHeaders,
  });
  response.end(body);
}

function oauthError(response, statusCode, error, errorDescription) {
  sendJson(response, statusCode, {
    error,
    ...(errorDescription ? { error_description: errorDescription } : {}),
  });
}

async function readBody(request) {
  const chunks = [];
  let total = 0;
  for await (const chunk of request) {
    total += chunk.length;
    if (total > MAX_BODY_BYTES) return null;
    chunks.push(chunk);
  }
  return Buffer.concat(chunks).toString("utf8");
}

export async function startDevOAuthServer({
  port = 0,
  algorithm = "RS256",
  subject = "acme/worker",
  defaultAudience,
  allowedScopes = DEFAULT_SCOPES,
  defaultScope = "payments:read budget:read",
  tokenTtlSec = 300,
  codeTtlMs = 60_000,
} = {}) {
  if (!SUPPORTED_ALGORITHMS.has(algorithm)) {
    throw new Error(`Unsupported algorithm "${algorithm}". Expected RS256 or ES256.`);
  }
  if (!Number.isInteger(port) || port < 0 || port > 65_535) {
    throw new Error("port must be an integer between 0 and 65535.");
  }

  const allowedScopeSet = new Set(allowedScopes);
  const { publicKey, privateKey } = await generateKeyPair(algorithm);
  const kid = `dev-${randomBytes(8).toString("hex")}`;
  const publicJwk = { ...(await exportJWK(publicKey)), kid, alg: algorithm, use: "sig" };
  const codes = new Map();
  let issuer = "";

  function pruneExpiredCodes(now) {
    for (const [key, record] of codes) {
      if (record.expiresAt <= now) codes.delete(key);
    }
  }

  function handleAuthorize(url, response) {
    const responseType = url.searchParams.get("response_type");
    const clientId = url.searchParams.get("client_id");
    const redirectUri = url.searchParams.get("redirect_uri");
    const codeChallenge = url.searchParams.get("code_challenge");
    const codeChallengeMethod = url.searchParams.get("code_challenge_method");
    const requestedScope = url.searchParams.get("scope");
    const resource = url.searchParams.get("resource") ?? undefined;
    const state = url.searchParams.get("state");

    if (responseType !== "code") {
      return oauthError(response, 400, "unsupported_response_type", "response_type must be code.");
    }
    if (!clientId || clientId.length > 512) {
      return oauthError(response, 400, "invalid_request", "client_id is required.");
    }
    if (!isValidRedirectUri(redirectUri)) {
      return oauthError(response, 400, "invalid_request", "redirect_uri must be a valid HTTPS or loopback HTTP URL.");
    }
    if (codeChallengeMethod !== "S256") {
      return oauthError(response, 400, "invalid_request", "code_challenge_method must be S256.");
    }
    if (!codeChallenge || !PKCE_CHALLENGE_RE.test(codeChallenge)) {
      return oauthError(response, 400, "invalid_request", "code_challenge must be a valid S256 base64url string.");
    }
    if (resource !== undefined && !isValidResource(resource)) {
      return oauthError(response, 400, "invalid_target", "resource must be a valid HTTPS or loopback HTTP URL.");
    }

    const scopeList = (requestedScope?.trim() || defaultScope).split(/\s+/).filter(Boolean);
    for (const scope of scopeList) {
      if (!allowedScopeSet.has(scope)) {
        return oauthError(response, 400, "invalid_scope", `Unsupported scope: ${scope}`);
      }
    }

    const now = Date.now();
    pruneExpiredCodes(now);
    if (codes.size >= MAX_PENDING_CODES) {
      return oauthError(response, 503, "temporarily_unavailable", "Too many pending authorization codes.");
    }

    const code = randomBytes(32).toString("base64url");
    codes.set(code, {
      clientId,
      redirectUri,
      codeChallenge,
      scope: scopeList.join(" "),
      resource,
      subject,
      expiresAt: now + codeTtlMs,
    });

    const target = new URL(redirectUri);
    target.searchParams.set("code", code);
    if (state !== null) target.searchParams.set("state", state);

    response.writeHead(302, {
      Location: target.href,
      "Cache-Control": "no-store",
    });
    response.end();
  }

  async function handleToken(request, response) {
    const rawBody = await readBody(request);
    if (rawBody === null) {
      return oauthError(response, 413, "invalid_request", "Request body exceeds maximum size.");
    }
    const contentType = (request.headers["content-type"] ?? "").split(";")[0].trim().toLowerCase();
    if (contentType !== "application/x-www-form-urlencoded") {
      return oauthError(response, 400, "invalid_request", "Content-Type must be application/x-www-form-urlencoded.");
    }

    const params = new URLSearchParams(rawBody);
    const grantType = params.get("grant_type");
    if (grantType !== "authorization_code") {
      return oauthError(response, 400, "unsupported_grant_type", "grant_type must be authorization_code.");
    }

    const code = params.get("code");
    const clientId = params.get("client_id");
    const redirectUri = params.get("redirect_uri");
    const codeVerifier = params.get("code_verifier");
    const tokenResource = params.get("resource") ?? undefined;

    if (!code) {
      return oauthError(response, 400, "invalid_request", "code is required.");
    }

    const record = codes.get(code);
    codes.delete(code);
    if (!record || record.expiresAt <= Date.now()) {
      return oauthError(response, 400, "invalid_grant", "Authorization code is invalid or expired.");
    }
    if (!clientId || clientId !== record.clientId) {
      return oauthError(response, 400, "invalid_grant", "client_id does not match authorization request.");
    }
    if (!redirectUri || redirectUri !== record.redirectUri) {
      return oauthError(response, 400, "invalid_grant", "redirect_uri does not match authorization request.");
    }
    if (!codeVerifier || !PKCE_VERIFIER_RE.test(codeVerifier)) {
      return oauthError(response, 400, "invalid_grant", "code_verifier is missing or malformed.");
    }

    const derivedChallenge = sha256Base64Url(codeVerifier);
    if (!safeEqualString(derivedChallenge, record.codeChallenge)) {
      return oauthError(response, 400, "invalid_grant", "PKCE code_verifier verification failed.");
    }

    if (tokenResource !== undefined && !isValidResource(tokenResource)) {
      return oauthError(response, 400, "invalid_target", "resource must be a valid HTTPS or loopback HTTP URL.");
    }
    if (record.resource && tokenResource && record.resource !== tokenResource) {
      return oauthError(response, 400, "invalid_target", "resource does not match authorization request.");
    }

    const audience = tokenResource ?? record.resource ?? defaultAudience;
    if (!audience) {
      return oauthError(response, 400, "invalid_target", "resource is required to determine token audience.");
    }

    const nowSec = Math.floor(Date.now() / 1000);
    const accessToken = await new SignJWT({
      scope: record.scope,
      client_id: record.clientId,
    })
      .setProtectedHeader({ alg: algorithm, kid, typ: "at+jwt" })
      .setIssuer(issuer)
      .setAudience(audience)
      .setSubject(record.subject)
      .setIssuedAt(nowSec)
      .setExpirationTime(nowSec + tokenTtlSec)
      .sign(privateKey);

    sendJson(response, 200, {
      access_token: accessToken,
      token_type: "Bearer",
      expires_in: tokenTtlSec,
      scope: record.scope,
    });
  }

  const server = createServer(async (request, response) => {
    try {
      if (request.method === "OPTIONS") {
        response.writeHead(204, {
          "Access-Control-Allow-Origin": "*",
          "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
          "Access-Control-Allow-Headers": "Content-Type, Authorization",
          "Access-Control-Max-Age": "600",
        });
        response.end();
        return;
      }

      const url = new URL(request.url ?? "/", issuer || "http://127.0.0.1");

      if (request.method === "GET" && url.pathname === "/.well-known/oauth-authorization-server") {
        sendJson(response, 200, {
          issuer,
          authorization_endpoint: `${issuer}/authorize`,
          token_endpoint: `${issuer}/token`,
          jwks_uri: `${issuer}/jwks.json`,
          response_types_supported: ["code"],
          grant_types_supported: ["authorization_code"],
          code_challenge_methods_supported: ["S256"],
          token_endpoint_auth_methods_supported: ["none"],
          scopes_supported: [...allowedScopeSet],
          client_id_metadata_document_supported: true,
        });
        return;
      }

      if (request.method === "GET" && url.pathname === "/jwks.json") {
        sendJson(response, 200, { keys: [publicJwk] });
        return;
      }

      if (request.method === "GET" && url.pathname === "/authorize") {
        handleAuthorize(url, response);
        return;
      }

      if (request.method === "POST" && url.pathname === "/token") {
        await handleToken(request, response);
        return;
      }

      oauthError(response, 404, "not_found", "Endpoint not found.");
    } catch {
      if (!response.headersSent) {
        oauthError(response, 500, "server_error", "Internal authorization server error.");
      } else {
        response.end();
      }
    }
  });

  server.listen(port, "127.0.0.1");
  await once(server, "listening");
  const boundPort = server.address().port;
  issuer = `http://127.0.0.1:${boundPort}`;

  const close = () =>
    new Promise((resolveClose, rejectClose) => {
      server.closeIdleConnections?.();
      server.close((error) => (error ? rejectClose(error) : resolveClose()));
    });

  return {
    server,
    port: boundPort,
    issuer,
    jwksUrl: `${issuer}/jwks.json`,
    metadataUrl: `${issuer}/.well-known/oauth-authorization-server`,
    authorizationEndpoint: `${issuer}/authorize`,
    tokenEndpoint: `${issuer}/token`,
    kid,
    algorithm,
    close,
  };
}

const isEntrypoint = process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url;

if (isEntrypoint) {
  const env = process.env;
  const port = Number(env.TSIX_DEV_OAUTH_PORT ?? 8788);
  const subject = env.TSIX_DEV_OAUTH_SUBJECT ?? "acme/worker";
  const defaultAudience = env.TSIX_DEV_OAUTH_AUDIENCE || undefined;
  const tokenTtlSec = Number(env.TSIX_DEV_OAUTH_TOKEN_TTL_SEC ?? 300);

  if (!Number.isInteger(port) || port < 0 || port > 65_535) {
    console.error("Set TSIX_DEV_OAUTH_PORT to a TCP port between 0 and 65535.");
    process.exitCode = 1;
  } else if (!Number.isInteger(tokenTtlSec) || tokenTtlSec <= 0) {
    console.error("Set TSIX_DEV_OAUTH_TOKEN_TTL_SEC to a positive integer.");
    process.exitCode = 1;
  } else {
    const auth = await startDevOAuthServer({ port, subject, defaultAudience, tokenTtlSec });
    console.error(`TSIX Dev OAuth 2.1 server listening on ${auth.issuer}`);
    console.error(`  Metadata:  ${auth.metadataUrl}`);
    console.error(`  JWKS:      ${auth.jwksUrl}`);
    console.error(`  Subject:   ${subject}`);
    console.error(`  Configure: TSIX_MCP_OAUTH_ISSUER=${auth.issuer} TSIX_MCP_OAUTH_JWKS_URL=${auth.jwksUrl}`);
    const shutdown = () => {
      auth.close().finally(() => process.exit(0));
    };
    process.on("SIGINT", shutdown);
    process.on("SIGTERM", shutdown);
  }
}
