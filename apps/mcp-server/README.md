# TSIX MCP server

The server exposes `get_payment_status`. Pass an `intent_id` to read the status from Payments Core. The tool needs a merchant key scoped to `intents:read`.

1. From the repository root, run `pnpm --filter @tsix/sdk build`.
2. Set `TSIX_PAYMENTS_BASE_URL` to your devnet Payments Core URL or a loopback URL for local tests. Set `TSIX_PAYMENTS_READ_TOKEN` through your MCP client's secret configuration.
3. Configure the client to launch `node` with the absolute path to `apps/mcp-server/src/stdio.js` as its only argument. The process reads its configuration from the environment and uses stdout for MCP messages.

Run `mise run test:ts` to start the server with both legacy and current MCP SDK clients against a loopback Payments fixture. Live payment status requires the intent handler from [Payments Core #53](https://github.com/dakewamama/TSIX/issues/53). Policy reads require their own Agent Control endpoint.

## get_budget

`get_budget` reads the configured agent's limits per mint from `GET /v1/organizations/{organization_id}/agents/{agent_id}/budget` with a signed request ([ADR 0048](../../docs/adr/0048-agent-budget-read-and-mcp-agent-credential.md)). It takes no arguments. Amounts and slots are decimal strings. Set `TSIX_AGENT_CONTROL_BASE_URL`, `TSIX_AGENT_ORGANIZATION_ID`, `TSIX_AGENT_ID` and `TSIX_AGENT_REQUEST_KEY_FILE` (the path of a file holding the agent's Ed25519 request key as base64 PKCS#8 on one line). `TSIX_AGENT_REQUEST_KEY` takes the key itself instead; set exactly one of the two, or startup fails. Prefer the file: an inline key ends up in plaintext in the MCP client's configuration file. The file is still a plaintext secret, so keep it outside the repository (or under `.keys/`) and readable only by your user. Errors never include the key or the file contents. Stdio starts with the Payments variables, the agent variables, or both. Over HTTP the tool needs the `budget:read` scope and a token whose `sub` is `<organization_id>/<agent_id>`. Agent Control answers `503` unless it reads Swig policy over RPC ([ADR 0049](../../docs/adr/0049-agent-control-solana-rpc-client.md)). [docs/runbooks/agent-budget-devnet.md](../../docs/runbooks/agent-budget-devnet.md) sets up a funded Swig agent wallet on devnet and the live checks in Claude Desktop, Claude Code and MCP Inspector.

## Streamable HTTP with OAuth

`src/http.js` serves the same tools over stateless Streamable HTTP as an OAuth 2.1 resource server ([ADR 0044](../../docs/adr/0044-mcp-http-oauth-resource-server.md)). It accepts JWT access tokens from one authorization server. A token must carry the configured issuer, an audience equal to the resource URL, an expiry and a subject, and must be signed by a key from the configured JWKS. The access token is never forwarded. Over HTTP, `get_payment_status` is off by default, because it reads with the operator's merchant `intents:read` key and any token with `payments:read` could then read every intent of that merchant. Set `TSIX_MCP_HTTP_MERCHANT_KEY_READS=enabled` to register it on dev or devnet deployments. Any other value leaves it unregistered, `tools/list` omits it and startup does not need the Payments variables. When enabled, the tool also needs the `payments:read` scope.

| Variable | Value |
|---|---|
| `TSIX_MCP_RESOURCE_URL` | Public URL of the MCP endpoint, for example `https://mcp.example/mcp`. Tokens must use it as their audience |
| `TSIX_MCP_OAUTH_ISSUER` | Issuer of the authorization server |
| `TSIX_MCP_OAUTH_JWKS_URL` | JWKS URL of the authorization server |
| `TSIX_MCP_HOST`, `TSIX_MCP_PORT` | Bind address, default `127.0.0.1:8787` |
| `TSIX_MCP_HTTP_MERCHANT_KEY_READS` | `enabled` registers `get_payment_status` with the merchant key. Default off, dev and devnet only |
| `TSIX_PAYMENTS_BASE_URL`, `TSIX_PAYMENTS_READ_TOKEN` | As for stdio. Required only when the opt-in is `enabled` |

URLs must use HTTPS, or HTTP on a loopback address. Run `pnpm --filter @tsix/mcp-server start:http`. A request without a valid token gets `401` with a `WWW-Authenticate` challenge that points to the protected resource metadata at `/.well-known/oauth-protected-resource/mcp`. A valid token without the tool's scope gets `403 insufficient_scope`.

`mise run test:ts` starts the HTTP server on loopback with a JWKS generated in the test. It drives the server with the official MCP client and covers a missing token, wrong audience, wrong issuer, an unknown signing key, an expired token, a missing scope, and a successful call from legacy and current clients.

MCP Inspector 2.16.0 in CLI mode, run through `npx` against a local loopback server with a pre-issued test token, listed the tool, read `requires_payment` for a fixture intent, and reported the missing scope for a token without `payments:read`. Without a token, Inspector found the OAuth challenge and stopped because no authorization server is configured for an interactive login.

## Payments Core integration check

The stdio tool was verified against the intent read handler in [Payments Core PR #148](https://github.com/dakewamama/TSIX/pull/148) at `5fad5be`. The service used PostgreSQL 18 with migration 6 and a restricted runtime role. Both MCP protocol versions returned `succeeded` for a seeded intent. A different merchant and a different key mode each received the same not-found result. A write-only key received a permission error. Claude Code returned the stored status through the local server.

To repeat the check, apply migrations to a disposable database and set up the [runtime read grants](https://github.com/dakewamama/TSIX/blob/5fad5bef378c25b401911158cf481eda503bf49d/docs/runbooks/payments-core-schema.md#provision-payment-intent-reads). Seed an intent in test mode, issue a test merchant key with `intents:read`, and start Payments Core on loopback. Point the stdio server at that endpoint and call `get_payment_status` with the seeded ID.
