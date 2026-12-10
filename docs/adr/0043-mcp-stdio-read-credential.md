# 0043. MCP stdio read tool uses a merchant read key

- Status: Accepted
- Date: 2026-12-08
- Deciders: Alex
- Owner: Alex
- Roadmap issue: AP-04

## Context

[ADR 0019](0019-mcp-server-design.md) says the MCP server forwards to agent-control and payments-core with the agent's credentials. Payments Core does not yet accept agent credentials. Its only read endpoint for payment intents authenticates merchant API keys scoped to `intents:read` ([ADR 0039](0039-payments-merchant-api-keys.md)). AP-04 needs one working read-only tool over stdio before agent credentials exist.

## Decision

- The stdio `get_payment_status` tool authenticates to Payments Core with a merchant API key that has only the `intents:read` scope. The operator supplies it through the process environment of the local MCP client.
- The key never appears in tool input or tool output, and the server holds no signing keys.
- Hosted Streamable HTTP tools (AP-05) keep the ADR 0019 rule and use agent-scoped credentials. This exception ends when Payments Core accepts agent credentials for intent reads, at which point the stdio tool switches to them.

## Alternatives considered

- Wait for agent credentials in Payments Core: blocks AP-04 on PC work that has no date.
- Reuse a merchant key with write scopes: gives a read-only tool authority it does not need.

## Consequences

- A local MCP client can read the status of any intent that belongs to the key's merchant and mode, not only intents created by one agent.
- The stdio tool cannot move funds or change policy with this key.
- Moving to agent credentials later changes configuration, not the tool's input or output.

## References

- [ADR 0019](0019-mcp-server-design.md)
- [ADR 0039](0039-payments-merchant-api-keys.md)
- [ADR 0044](0044-mcp-http-oauth-resource-server.md) extends this exception to the hosted HTTP read tool
- Issue #84
