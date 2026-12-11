# 0019. MCP server: stateless Streamable HTTP, OAuth resource server, no keys

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Alex
- Roadmap issue: AP-04

## Context

Agents reach TSIX through MCP. The current MCP specification (2026-07-28) is stateless: no initialize handshake or session header on Streamable HTTP, and dynamic client registration is deprecated in favour of Client ID Metadata Documents. The spec requires narrowly scoped tools with no raw keys or unrestricted signing.

## Decision

- `apps/mcp-server` uses `@modelcontextprotocol/server` 2.4.0 and Zod 4.6.7 for tool schemas. Stdio protocol tests use `@modelcontextprotocol/client` 2.4.0. The hosted transport will use Hono.
- Transports: stdio for local clients, stateless Streamable HTTP for hosted use.
- HTTP auth: OAuth 2.1 resource server, tokens scoped to one agent and to scopes such as `payments:read` and `payments:execute`.
- The server holds no signing keys. It forwards to agent-control and payments-core with the agent's credentials.
- Tools: get_budget, list_policies, create_payment_request, inspect_payment, pay, get_payment_status, get_approval_status, list_transactions. No tool edits policy or accepts arbitrary transactions. `pay` returns an approval handoff when approval is required.

## Alternatives considered

- Python MCP server: the TypeScript SDK is the reference implementation.
- Stateful sessions: contrary to the current spec.
- Keys inside the MCP server: a compromise would bypass enforcement layers.

## Consequences

- A compromised MCP server is still bounded by on-chain limits, Turnkey policy and approvals.
- The v2 SDK serves the 2026-07-28 protocol and supports legacy clients over stdio. AP-04 verifies client compatibility for TSIX.

## References

- docs/architecture/system-design.md section 6
- [0043](0043-mcp-stdio-read-credential.md) amends the credential rule for the stdio read tool
- [0044](0044-mcp-http-oauth-resource-server.md) records the HTTP transport, OAuth resource server and its dependencies
- [0048](0048-agent-budget-read-and-mcp-agent-credential.md) amends the no-signing-keys rule with an exception for one agent's Agent Control request key
- [MCP TypeScript SDK 2.4.0](https://github.com/modelcontextprotocol/typescript-sdk/releases/tag/v2.4.0)
- [SDK stdio transport](https://github.com/modelcontextprotocol/typescript-sdk/blob/v2.4.0/docs/serving/stdio.md)
