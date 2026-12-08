# TSIX MCP server over stdio

The server exposes `get_payment_status`. Pass an `intent_id` to read the status from Payments Core. The tool needs a merchant key scoped to `intents:read`.

1. From the repository root, run `pnpm --filter @tsix/sdk build`.
2. Set `TSIX_PAYMENTS_BASE_URL` to your devnet Payments Core URL or a loopback URL for local tests. Set `TSIX_PAYMENTS_READ_TOKEN` through your MCP client's secret configuration.
3. Configure the client to launch `node` with the absolute path to `apps/mcp-server/src/stdio.js` as its only argument. The process reads its configuration from the environment and uses stdout for MCP messages.

Run `mise run test:ts` to start the server with both legacy and current MCP SDK clients against a loopback Payments fixture. Live payment status requires the intent handler from [Payments Core #53](https://github.com/dakewamama/TSIX/issues/53). Budget and policy reads require their own Agent Control endpoints.

## Payments Core integration check

The stdio tool was verified against the intent read handler in [Payments Core PR #148](https://github.com/dakewamama/TSIX/pull/148) at `5fad5be`. The service used PostgreSQL 18 with migration 6 and a restricted runtime role. Both MCP protocol versions returned `succeeded` for a seeded intent. A different merchant and a different key mode each received the same not-found result. A write-only key received a permission error. Claude Code returned the stored status through the local server.

To repeat the check, apply migrations to a disposable database and set up the [runtime read grants](https://github.com/dakewamama/TSIX/blob/5fad5bef378c25b401911158cf481eda503bf49d/docs/runbooks/payments-core-schema.md#provision-payment-intent-reads). Seed an intent in test mode, issue a test merchant key with `intents:read`, and start Payments Core on loopback. Point the stdio server at that endpoint and call `get_payment_status` with the seeded ID.
