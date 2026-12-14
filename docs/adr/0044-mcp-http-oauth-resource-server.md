# 0044. MCP Streamable HTTP as an OAuth resource server

- Status: Accepted
- Date: 2026-12-09
- Deciders: Alex
- Owner: Alex
- Roadmap issue: AP-05

## Context

[ADR 0019](0019-mcp-server-design.md) chose stateless Streamable HTTP for hosted MCP, Hono for the hosted transport, and an OAuth 2.1 resource server for HTTP auth. The MCP authorization spec for protocol 2026-07-28 requires a protected server to validate access tokens issued for its own resource URL (RFC 8707 audience binding), to publish OAuth Protected Resource Metadata (RFC 9728), and to answer an unauthenticated request with `401` and a `WWW-Authenticate` challenge that points to that metadata. Client registration, including Client ID Metadata Documents, happens at the authorization server, not at the MCP server.

`@modelcontextprotocol/server` 2.4.0 already ships the resource-server pieces: `requireBearerAuth`, `getOAuthProtectedResourceMetadataUrl`, `buildOAuthProtectedResourceMetadata` and per-tool `scopeChallenge` with `requireScopes`. It does not verify JWTs itself; the caller supplies a token verifier. TSIX has no authorization server of its own yet, and Agent Control publishes no budget endpoint (`contracts/openapi/agent-control.v1.yaml` covers identity only), so `get_budget` cannot be served.

## Decision

- Dependencies, pinned exactly: `hono` 4.13.21, `@hono/node-server` 2.1.11, `@modelcontextprotocol/hono` 2.0.2 (the Hono adapter released alongside server 2.4.0) and `jose` 6.2.18. Each was published at least two weeks before adoption.
- `apps/mcp-server/src/http.js` serves `createMcpHandler` from server 2.4.0 on a `createMcpHonoApp` app. Every request gets a fresh `McpServer`, with no sessions. Legacy 2025 clients use the SDK's stateless fallback.
- Token verification uses `jose` against a JWKS URL from configuration. A token must carry the configured `iss` and an `aud` equal to the server's resource URL. It also needs a valid `exp` and `sub` and a signature by a JWKS key using RS256, PS256, ES256 or EdDSA. Scopes come from the space-separated `scope` claim (RFC 9068). The SDK gate repeats the audience check with `expectedResource` and rejects expired tokens.
- The server publishes RFC 9728 metadata at the path-aware well-known URL. It lists the configured issuer as the only authorization server and `payments:read` as the supported scope. Missing or invalid tokens get `401 invalid_token` with `resource_metadata` in `WWW-Authenticate`.
- Tool access is gated per tool with `scopeChallenge`. `get_payment_status` requires `payments:read`, and a token without it gets `403 insufficient_scope` naming that scope. Discovery and `tools/list` need only a valid token.
- The MCP access token is never forwarded upstream. Until Payments Core accepts agent credentials, the HTTP `get_payment_status` can read intents with the operator-configured `intents:read` merchant key that [ADR 0043](0043-mcp-stdio-read-credential.md) allows for stdio. Over HTTP this is a dev and devnet only exception and it is off by default. The tool is registered only when `TSIX_MCP_HTTP_MERCHANT_KEY_READS` is exactly `enabled`. Otherwise `tools/list` omits it, a call is rejected, and startup does not require `TSIX_PAYMENTS_BASE_URL` or `TSIX_PAYMENTS_READ_TOKEN`. The exception ends under the same condition as ADR 0043.
- Configuration comes from environment variables: `TSIX_MCP_RESOURCE_URL`, `TSIX_MCP_OAUTH_ISSUER`, `TSIX_MCP_OAUTH_JWKS_URL`, `TSIX_MCP_HOST`, `TSIX_MCP_PORT`, `TSIX_MCP_HTTP_MERCHANT_KEY_READS`, and, when that opt-in is set, `TSIX_PAYMENTS_BASE_URL` and `TSIX_PAYMENTS_READ_TOKEN`. URLs must be HTTPS, or HTTP on a loopback address. `Host` must match the resource URL's host name.
- `get_budget` waits for an Agent Control budget endpoint in `contracts/openapi/agent-control.v1.yaml`. It will use the same gate with its own scope.

## Alternatives considered

- Pass the MCP access token through to Payments Core: the MCP spec forbids token passthrough, and Payments Core does not accept these tokens.
- Token introspection (RFC 7662) instead of local JWT checks: needs an authorization server endpoint we do not have and a network call per request. A different `OAuthTokenVerifier` can be swapped in later.
- `@modelcontextprotocol/node` with plain `node:http`: ADR 0019 names Hono, and the Hono adapter adds Host and Origin checks and a body size limit.
- Endpoint-wide `requiredScopes`: one scope for every tool would block discovery and could not express tools with different scopes.

## Consequences

- Any MCP client that holds a token from the configured authorization server can call the tools that its scopes allow. TSIX still needs to choose and configure an authorization server that supports Client ID Metadata Documents. Until then, MCP Inspector can only call the server with a pre-issued token.
- With the opt-in enabled, a token with `payments:read` can read any intent of that merchant and mode, not only intents created by the token's agent.
- The HTTP server holds no signing keys. Losing the JWKS endpoint makes requests fail with `500`; they are not accepted.
- Moving to agent credentials changes configuration and the upstream call, not the tool's input or output.

## References

- [ADR 0019](0019-mcp-server-design.md)
- [ADR 0043](0043-mcp-stdio-read-credential.md)
- [ADR 0048](0048-agent-budget-read-and-mcp-agent-credential.md) amends the no-signing-keys consequence: the HTTP server may hold one agent's Agent Control request key for `get_budget`
- [MCP authorization, 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization)
- [SDK authorization guide](https://github.com/modelcontextprotocol/typescript-sdk/blob/v2.4.0/docs/serving/authorization.md)
- [SDK Hono guide](https://github.com/modelcontextprotocol/typescript-sdk/blob/v2.4.0/docs/serving/hono.md)
- RFC 9728, RFC 8707, RFC 9068, RFC 6750
- Issue #85
