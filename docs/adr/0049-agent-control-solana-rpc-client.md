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
- `RpcPolicySource` calls `getSlot` and `getAccountInfo` with `commitment: finalized` and `encoding: base64`. Every account read passes the last observed finalized slot as `minContextSlot` (reading one first if none was observed) and refuses a response whose context slot is below it; the snapshot slot is the response context slot. Requests time out (3 s connect, 5 s total), never follow redirects and cap the response at 1 MiB.
- The source decodes one Swig role per account into the mirror's `PolicyRecord`: `TokenLimit` and `TokenRecurringLimit` become per-mint budgets. A removed role is `Revoked` and a missing or closed account is `Closed`. Any layout or meaning it cannot account for (unknown permission, an unbounded `All` or `ManageAuthority` grant, two limits for one mint, a zero window, bad boundaries, a role authority other than the bound key) is a named error and the read fails closed.
- The bytes after the last role (the Swig tail) are validated like the program's `validate_strict`: rent claimer, active sub-account count and config seed prefix entries are accepted; unknown kinds, repeated kinds and malformed entries fail closed. An authorization lock reserves wallet funds that SignV2 refuses to let other roles spend, which role limits cannot express without the wallet balance, so a lock still active at the snapshot slot (non-zero amount, `expiry_slot` above the slot) fails the read closed rather than reporting a budget the chain would not honor. Expired and fully captured locks are accepted.
- `AGENT_CONTROL_SOLANA_RPC_URL` enables the source. Startup refuses a URL that contains `mainnet` in any case, then calls `getGenesisHash`: devnet (`EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`) is accepted, mainnet-beta is refused, and any other cluster is accepted as a local validator only on a loopback host or with `AGENT_CONTROL_SOLANA_LOCALNET=true` (for example a Compose validator). `AGENT_CONTROL_SWIG_BINDINGS` maps each agent to its Swig account, role id and the role's Ed25519 authority key (`organization/agent=ACCOUNT#ROLE@AUTHORITY[>organization/agent]`, base58, comma-separated); one account serves one agent. The optional `>organization/agent` suffix names the parent a delegated agent draws its authority from. A parent must itself be bound; an unknown parent, a cycle or a chain deeper than 3 parent links is refused at startup. The authority is the on-chain signing key, distinct from the request key ([0020](0020-agent-request-auth.md)), so it is checked against the binding only. `AGENT_CONTROL_POLICY_MAX_LAG_SLOTS` (default 150) bounds how stale a cached snapshot may be. Without an RPC URL the budget endpoint keeps answering `503`.
- Delegation containment is enforced in the read path (AC-09). A budget read follows the parent chain from one finalized watermark and caps every child mint by each ancestor's window limit and uncommitted amount. A mint an ancestor does not allow is capped to zero, and a revoked or closed ancestor zeroes every mint of its descendants. Inspection applies the same cap, so `POST .../inspections` refuses an amount above the parent even when the child's own role allows it. Swig roles are flat ([0015](0015-agent-enforcement-swig-vs-vault.md)), so the ancestor is not charged on chain; the cap is an off-chain mirror rule bounded by the child's own on-chain role.
- The budget response carries `settled` and `unresolved` in integer base units beside `limit` and `remaining`. A revoked or closed role keeps its last finalized `settled` and `unresolved` amounts, so existing commitments stay visible, while `remaining` reads zero and new spends are refused. The last-known figures are held in memory; a restart loses them until AC-07 persists real commitments.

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
