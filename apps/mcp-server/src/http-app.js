import { createMcpHonoApp } from "@modelcontextprotocol/hono";
import {
  OAuthError, OAuthErrorCode, buildOAuthProtectedResourceMetadata, createMcpHandler,
  getOAuthProtectedResourceMetadataUrl, requireBearerAuth,
} from "@modelcontextprotocol/server";
import { cors } from "hono/cors";
import { createRemoteJWKSet, errors, jwtVerify } from "jose";
import { PAY_SCOPE, createServer } from "./index.js";

export const SCOPES_SUPPORTED = ["payments:read", "budget:read"];
const ALGORITHMS = ["RS256", "PS256", "ES256", "EdDSA"];
const MAX_REQUEST_BODY_SIZE = 65_536;

function isUpstreamFailure(error) {
  return !(error instanceof errors.JOSEError) || error instanceof errors.JWKSTimeout ||
    error instanceof errors.JWKSInvalid || error.code === errors.JOSEError.code;
}

export function createTokenVerifier({ issuer, resourceUrl, jwks }) {
  return {
    async verifyAccessToken(token) {
      const { payload } = await jwtVerify(token, jwks, {
        issuer,
        audience: resourceUrl.href,
        algorithms: ALGORITHMS,
        requiredClaims: ["exp", "sub"],
      }).catch((error) => {
        if (isUpstreamFailure(error)) throw error;
        const message = error instanceof errors.JWTExpired ? "Access token has expired" : "Access token is invalid";
        throw new OAuthError(OAuthErrorCode.InvalidToken, message);
      });
      return {
        token,
        clientId: typeof payload.client_id === "string" ? payload.client_id : payload.sub,
        scopes: typeof payload.scope === "string" ? payload.scope.split(" ").filter(Boolean) : [],
        expiresAt: payload.exp,
        resource: resourceUrl,
        extra: { subject: payload.sub },
      };
    },
  };
}

export function createHttpApp({
  resourceUrl, issuer, jwksUrl, baseUrl, token, agent,
  merchantKeyReads = false, enablePay = false, payTimeoutMs, host = "127.0.0.1",
}) {
  const scopesSupported = enablePay ? [...SCOPES_SUPPORTED, PAY_SCOPE] : SCOPES_SUPPORTED;
  const metadata = buildOAuthProtectedResourceMetadata({
    oauthMetadata: { issuer },
    resourceServerUrl: resourceUrl,
    scopesSupported,
    resourceName: "TSIX MCP",
  });
  const resourceMetadataUrl = getOAuthProtectedResourceMetadataUrl(resourceUrl);
  const gate = requireBearerAuth({
    verifier: createTokenVerifier({ issuer, resourceUrl, jwks: createRemoteJWKSet(jwksUrl) }),
    expectedResource: resourceUrl,
    resourceMetadataUrl,
  });
  const agentSubject = agent && `${agent.organizationId}/${agent.agentId}`;
  const handler = createMcpHandler(({ authInfo }) => createServer({
    ...(merchantKeyReads ? { baseUrl, token } : {}),
    agent: agentSubject && authInfo?.extra?.subject === agentSubject ? agent : undefined,
    enablePay,
    payTimeoutMs,
  }));
  const app = createMcpHonoApp({ host, allowedHosts: [resourceUrl.hostname], maxRequestBodySize: MAX_REQUEST_BODY_SIZE });

  app.get(new URL(resourceMetadataUrl).pathname, (c) => c.json(metadata, 200, { "Access-Control-Allow-Origin": "*" }));
  // Browser clients send a preflight without credentials, so it must be answered before the bearer gate.
  // The adapter's Origin check has already run; any origin that reaches this point is allowed.
  app.use(resourceUrl.pathname, cors({
    origin: (origin) => origin,
    allowMethods: ["GET", "POST", "DELETE", "OPTIONS"],
    allowHeaders: ["Authorization", "Content-Type", "Accept", "Mcp-Protocol-Version", "Mcp-Session-Id", "Last-Event-ID"],
    exposeHeaders: ["WWW-Authenticate", "Mcp-Session-Id", "Mcp-Protocol-Version"],
    maxAge: 600,
  }));
  app.all(resourceUrl.pathname, async (c) => {
    const auth = await gate(c.req.raw);
    if (auth instanceof Response) return auth;
    return handler.fetch(c.req.raw, { authInfo: auth, parsedBody: c.get("parsedBody") });
  });
  return { app, resourceMetadataUrl, close: () => handler.close() };
}
