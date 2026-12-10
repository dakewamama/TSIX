# 0049. Agent Control reads Swig policy over Solana JSON-RPC with reqwest

- Status: Accepted
- Date: 2026-12-10
- Accepted: 2026-12-10 (approved by Alex for the Deciders)
- Deciders: Dake, Alex, Jeremy
- Owner: Alex
- Roadmap issue: AC-04

## Context

The policy mirror (AC-04, #74) caches slot-tagged snapshots of on-chain policy and falls back to an RPC read through its `PolicySource` trait. On-chain Swig limits are authoritative ([0015](0015-agent-enforcement-swig-vs-vault.md)). [0048](0048-agent-budget-read-and-mcp-agent-credential.md) left the budget endpoint answering `503` until a real source existed, and rejected an RPC client in the handler because it needed a dependency. Agent Control has no HTTP client. The chain indexer already uses `reqwest 0.12` with `default-features = false` and the `json` and `rustls-tls` features.

## Decision

- Add `reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls"] }` to `services/agent-control`, the same requirement as `services/chain-indexer`. `Cargo.lock` gains one dependency edge and no new crate versions; `cargo tree -d -p agent-control` lists the same duplicated crates before and after.
- `RpcPolicySource` calls `getSlot` and `getAccountInfo` with `commitment: finalized` and `encoding: base64`. The account read passes the last observed finalized slot as `minContextSlot`, and the snapshot slot is the response context slot. Requests time out (3 s connect, 5 s total), never follow redirects and cap the response at 1 MiB.
- The source decodes one Swig role per account into the mirror's `PolicyRecord`: `TokenLimit` and `TokenRecurringLimit` become per-mint budgets. A removed role is `Revoked` and a missing or closed account is `Closed`. Any layout or meaning it cannot account for (unknown permission, an unbounded `All` or `ManageAuthority` grant, two limits for one mint, a zero window, bad boundaries) is a named error and the read fails closed.
- `AGENT_CONTROL_SOLANA_RPC_URL` enables the source. Startup refuses a URL that contains `mainnet` in any case. `AGENT_CONTROL_SWIG_BINDINGS` maps each agent to its Swig account and role id (`organization/agent=ACCOUNT#ROLE`, comma-separated); one account serves one agent. `AGENT_CONTROL_POLICY_MAX_LAG_SLOTS` (default 150) bounds how stale a cached snapshot may be. Without an RPC URL the budget endpoint keeps answering `503`.

## Alternatives considered

| Option | Why not |
|---|---|
| `solana-client` / `solana-rpc-client` | Pulls in a large Agave dependency tree for two JSON-RPC calls |
| `hyper` client directly | Needs TLS, pooling and timeout wiring that `reqwest` already provides in the lockfile |
| Wait for the indexer to fill the mirror | The mirror still needs an RPC fallback when stale, which AC-04 requires |

## Consequences

- Positive: `GET .../budget` returns real Swig limits; the mirror has a production fallback; no new crates enter the lockfile.
- Negative: agent-to-account bindings live in configuration until registration records the Swig account. Every budget read makes one `getSlot` call to observe the watermark.
- Follow-up issues: #74 (indexer-fed deliveries into the mirror), AC-08 (inspection adopts the mirror).

## References

- [0015](0015-agent-enforcement-swig-vs-vault.md), [0048](0048-agent-budget-read-and-mcp-agent-credential.md)
- `docs/research/ac-03-swig-adapter.md`; Swig state layout from `anagrambuild/swig-wallet` at `c6412783` (read only, not linked)
- `docs/formal/PolicyMirror.tla`
- Issues #74, #84, #85
