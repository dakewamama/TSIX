# 0048. Agent budget read endpoint and the MCP agent request key

- Status: Accepted
- Date: 2026-12-10
- Accepted: 2026-12-10
- Deciders: Dake, Alex, Jeremy
- Owner: Alex
- Roadmap issue: AP-04, AP-05
- Issue: #84 (AP-04), #85 (AP-05)
- Supersedes: none. Amends [0019](0019-mcp-server-design.md) and [0044](0044-mcp-http-oauth-resource-server.md)

## Context

`get_budget` is the first Agent Control tool in the MCP server and the framework adapters ([0041](0041-vercel-ai-sdk-adapter.md), [0042](0042-openai-agents-sdk-adapter.md)). Agent Control published no budget endpoint. On-chain Swig limits are authoritative ([0015](0015-agent-enforcement-swig-vs-vault.md)): per-mint `TokenLimit` and `TokenRecurringLimit` with slot windows. The policy mirror that caches them (AC-04, #74) is in progress. Agent Control authenticates agents with signed requests from an Ed25519 request key that grants no transfer permission. [0019](0019-mcp-server-design.md) says the MCP server forwards with the agent's credentials and holds no signing keys; [0044](0044-mcp-http-oauth-resource-server.md) forbids forwarding the MCP access token.

## Decision

- `GET /v1/organizations/{organization_id}/agents/{agent_id}/budget` returns, per mint, `limit`, `remaining` and `window_slots` (null for a limit that never resets) as decimal strings, plus `as_of_slot`. It uses the same signed-request authentication as the identity read, so an agent can read only its own budget within its own organization. `404` means no budget is configured; `503` means the budget source is unavailable or inconsistent.
- The handler reads through a `BudgetSource` trait. Until the policy mirror implements it, the service wires a source that always answers `503`.
- This is an explicit exception to the [0019](0019-mcp-server-design.md) rule that the MCP server holds no signing keys. The MCP server and the adapters may hold one agent's Agent Control request key. That key signs Agent Control requests only and cannot sign transactions or move funds; the exception covers no other key. Stdio reads `TSIX_AGENT_CONTROL_BASE_URL`, `TSIX_AGENT_ORGANIZATION_ID`, `TSIX_AGENT_ID` and `TSIX_AGENT_REQUEST_KEY` (base64 PKCS#8).
- Over HTTP, `get_budget` requires the `budget:read` scope and is registered only for a token whose `sub` is `<organization_id>/<agent_id>` of the configured agent. Other tokens do not see it. The access token is still never forwarded.
- Tool input is empty; the model cannot choose the organization or agent.

## Alternatives considered

| Option | Why not |
|---|---|
| Add a budgets table now | Duplicates the AC-04 policy mirror and would conflict with it |
| Read Swig accounts over RPC in the handler | Needs an RPC client dependency and duplicates AC-04's fallback |
| Registry bearer token for budget reads | Operator credential; would let one caller read every agent's budget |
| Per-subject request keys in the HTTP server | Needs a key store and an authorization server mapping we do not have yet |

## Consequences

- Positive: the contract, generated clients, MCP tool and adapter verbs are fixed; AC-04 only implements `BudgetSource`.
- Negative: until AC-04 lands, live calls return `503` and tools report the budget as unavailable. One HTTP deployment serves one agent's budget.
- Residual threat: a compromised MCP server, or a compromised host of an adapter, can make signed Agent Control requests as the configured agent. Today that means reading the agent's identity and budget; it cannot sign transactions, and any future Agent Control endpoint that accepts this key must be reviewed against this exception.
- Residual threat: the HTTP deployment holds one request key, and every access token whose `sub` matches `<organization_id>/<agent_id>` uses it. A token issued for that subject to any client reaches the same key, so the authorization server's issuance for that subject is part of the trust boundary until per-subject credentials exist.
- Follow-up issues: #74 (AC-04) implements `BudgetSource`; a later ADR moves HTTP to per-subject credentials once an authorization server exists.

## References

- [0019](0019-mcp-server-design.md): this record is an exception to its no-signing-keys rule
- [0044](0044-mcp-http-oauth-resource-server.md): this record adds the agent request key to the HTTP server
- Issues #74, #84, #85
