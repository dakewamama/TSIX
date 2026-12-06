# TSIX MCP server over stdio

The server exposes `get_payment_status`. Pass an `intent_id` to read the status from Payments Core. The tool needs a merchant key scoped to `intents:read`.

1. From the repository root, run `pnpm --filter @tsix/sdk build`.
2. Set `TSIX_PAYMENTS_BASE_URL` to your devnet Payments Core URL or a loopback URL for local tests. Set `TSIX_PAYMENTS_READ_TOKEN` through your MCP client's secret configuration.
3. Configure the client to launch `node` with the absolute path to `apps/mcp-server/src/stdio.js` as its only argument. The process reads its configuration from the environment and uses stdout for MCP messages.

Run `mise run test:ts` to start the server with both legacy and current MCP SDK clients against a loopback Payments fixture. Live payment status requires the intent handler from [Payments Core #53](https://github.com/dakewamama/TSIX/issues/53). Budget and policy reads require their own Agent Control endpoints.
