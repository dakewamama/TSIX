# 0019. MCP server: stateless Streamable HTTP, OAuth resource server, no keys

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Alex
- Roadmap issue: AP-04

## Context

Agents reach TSIX through MCP. The current MCP specification (2026-07-28) is stateless: no initialize handshake or session header on Streamable HTTP, and dynamic client registration is deprecated in favour of Client ID Metadata Documents. The spec requires narrowly scoped tools with no raw keys or unrestricted signing.

## Decision

- `apps/mcp-server` in TypeScript on the official MCP SDK v2 (exact version pinned after checking stability), served on Hono.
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
- SDK v2 stability must be confirmed before AP-04.

## References

- docs/architecture/system-design.md section 6
