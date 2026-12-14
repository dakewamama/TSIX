# 0053. Consolidated platform architecture decision

- Status: Accepted
- Date: 2026-12-14
- Deciders: Dake, Alex, Jeremy
- Owner: Jeremy
- Roadmap issue: RS-12 (#44)
- Supersedes: none

## Context

[ADR 0025](0025-build-vs-buy-gate.md) established the M2 build-versus-buy selection gate required by the team specification: compose existing Solana payment protocols, wallet permissions, and accounting infrastructure first, and build custom programs or services only where runnable spike evidence shows a gap.

All M2 evaluation spikes (`RS-01` through `RS-07`), protocol experiments (`RS-08` through `RS-11`), and the `PP-02` escrow gap analysis have completed. `docs/architecture/system-design.md` still listed Phase 2 components as candidates and left M3/M4 backlog pruning undecided. This ADR consolidates the final Phase 2 platform architecture across every gated component and records which M3/M4 issues become redundant.

## Decision

Lock the Phase 2 platform architecture as decided across all M2-gated components, update `docs/architecture/system-design.md` from candidate to decided, and ratify the consolidated selection-gate ADRs (`0014`, `0015`, `0016`, `0018`, `0040`, `0046`, `0047`, `0052`):

| Capability | Decided architecture | Dropped or deferred alternative | Authoritative ADR |
|---|---|---|---|
| Agent spending limits, roles, revocation | **Swig** (`swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`) via internal adapter in `services/agent-control` (`AC-03`) and Solana JSON-RPC reads (`AC-04`) | Custom `tsix_agent_vault` program (deferred for MVP) | [ADR 0015](0015-agent-enforcement-swig-vs-vault.md), [ADR 0049](0049-agent-control-solana-rpc-client.md) |
| Recurring payments | **Solana Subscriptions** (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`, MIT) via `crates/tsix_subscriptions` (`PP-03`) and `payments-core` River keeper (`PC-17`) | Custom `SubVault` and `SubAuthority` in `tsix_payments` (dropped for MVP) | [ADR 0016](0016-recurring-subscriptions-vs-custom.md) |
| Metered sessions | **Payment Channels v1** (`CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX`, MIT) for `RS-10` shared exposure and post-MVP metered sessions (`X-02`) | Custom payment-channel program (not built) | [ADR 0047](0047-payment-channels-metered-sessions.md) |
| Agent payment protocols (x402, MPP, AP2) and MCP payments | Reuse **Pay Kit** client interfaces where wire contracts hold; keep **Pay CLI** as sandbox reference; keep external facilitator for compatible direct transfers and build a TSIX facilitator only if `X-01` proves program-tx incompatibility; defer **AP2**; run MCP server (`AP-04`..`AP-06`) over TSIX public APIs | Building all protocol clients custom | [ADR 0018](0018-agent-payment-protocols.md), [ADR 0019](0019-mcp-server-design.md) |
| Fee payment / gasless relayer | **Kora** (`v3.0.0`, MIT, `@solana/kora@0.3.0`) as external JSON-RPC 2.0 sidecar behind a narrow `Relayer` interface with Turnkey signer backend | Custom relayer in `payments-core` (dropped) | [ADR 0046](0046-kora-fee-payer-relayer.md) |
| Provider routing and connectors | Focused **Go routing engine** inside `services/payments-core/internal/routing` (`PC-13`) with `RouteProvider` (`direct`, `swap` via Jupiter Swap v2 / `MockSwapProvider`, `ramp` via Circle Mint), integer base-unit ranking, circuit breakers, and fail-closed failover | Hyperswitch server or `euclid` crate extraction (rejected) | [ADR 0052](0052-payment-routing-engine.md) (supersedes [ADR 0017](0017-routing-hyperswitch-vs-go.md)) |
| Ledger and reconciliation | **PostgreSQL double-entry ledger** inside `services/payments-core` (`PC-06`) sharing one ACID transaction with intent state and River jobs | Formance ledger (rejected for MVP due to rollback atomicity gap) | [ADR 0014](0014-ledger-postgres-vs-formance.md) |
| One-time payment intent settlement | Custom **`programs/tsix_payments`** Anchor program (`9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1`, SBPF V3) for one-shot `PaymentIntent` PDAs (`PP-01`) | Plain SPL transfer with Solana Pay reference only (permits duplicate settlement) | [ADR 0040](0040-direct-payment-intent-rail.md), [ADR 0051](0051-sbpf-v3-for-devnet-deploys.md) |
| Escrow and dispute resolution (`PP-02`) | **Deferred for MVP** (Option A from [PP-02 escrow gap analysis](../research/pp-02-escrow-gap.md)). One-shot payments settle via `tsix_payments` and metered sessions via Payment Channels v1; no on-chain escrow custody or arbiter layer ships in MVP. | Custom `Escrow` PDA in `tsix_payments` (dropped for MVP) | This ADR (`0053`), [ADR 0040](0040-direct-payment-intent-rail.md), [ADR 0047](0047-payment-channels-metered-sessions.md) |
| Payment requests | **Solana Pay** used directly | None | [ADR 0006](0006-product-independence.md), [ADR 0040](0040-direct-payment-intent-rail.md) |

### Shared exposure research outcome

`RS-10` ([docs/research/rs-10-shared-exposure.md](../research/rs-10-shared-exposure.md)) and [ADR 0050](0050-lean-formal-proofs.md) confirmed that Swig `TokenLimit` and `AuthorizationLock` enforce a shared ceiling across direct payments and Payment Channels v1 deposits on-chain, while `withdrawPayer` refunds return tokens to the wallet without replenishing `TokenLimit` spend counters. `agent-control` models this explicitly in its `Financial commitment` records rather than building `tsix_agent_vault` for MVP.

### M3 and M4 backlog pruning

Reviewing all open M3 (`Payments platform`) and M4 (`Agent controls platform`) issues against the consolidated decisions yields one redundant issue to close:

- **Close `#65` (`PP-02: Escrow (if needed after M2)`)**: Defer on-chain escrow and arbiter dispute resolution past MVP (Option A in [docs/research/pp-02-escrow-gap.md](../research/pp-02-escrow-gap.md)). Close with links to [ADR 0053](0053-consolidated-platform-architecture.md), [ADR 0040](0040-direct-payment-intent-rail.md), and [ADR 0047](0047-payment-channels-metered-sessions.md). Any future dispute feature requires explicit product and custody decisions (timeout default and arbiter key custody) and a dedicated ADR.

All remaining open M3 issues (`#52` `PC-08`, `#54` `PC-10`, `#55` `PC-11`, `#57` `PC-13`, `#58` `PC-14`, `#59` `PC-15`, `#60` `PC-16`, `#61` `PC-17`, `#62` `PC-18`) and M4 issues (`#74` `AC-04`, `#76` `AC-06`, `#77` `AC-07`, `#78` `AC-08`) remain required and aligned with the selected components (`#79` `AC-09` is already closed).

## Alternatives considered

- **Build custom `tsix_agent_vault`, `SubVault`/`SubAuthority`, and `Escrow` PDAs in MVP:** Rejected because Swig, Solana Subscriptions, and Payment Channels v1 already provide audited on-chain primitives for limits, recurring pulls, and metered escrow, and building custom programs would multiply audit surface before launch.
- **Keep `PP-02` open and build an arbiter-only slice on `tsix_payments` (Option B) or 2-of-3 off-chain arbitration (Option D):** Rejected for MVP because neither the timeout default (payer-protective versus merchant-protective) nor arbiter key custody has a product requirement for launch.

## Consequences

- Positive: Single custom Phase 2 Solana program (`tsix_payments`, focused strictly on one-shot payment intents), zero unresolved M2 candidates in `system-design.md`, and clear implementation boundaries for M3, M4, and M5.
- Negative: External program constraints recorded in individual ADRs apply until revisited (flat Swig roles without ancestor-charging delegation, off-chain keeper-fee split detection in `PC-17`, Kora post-audit baseline check in `X-07`, and no on-chain dispute arbiter in MVP).
- Follow-up: Close `#65` (`PP-02`) with a link to this ADR; verify architecture consistency continuously via `tools/scripts/test/rs12-architecture.test.mjs`.

## References

- [docs/architecture/system-design.md](../architecture/system-design.md)
- [docs/research/pp-02-escrow-gap.md](../research/pp-02-escrow-gap.md)
- [docs/research/rs-10-shared-exposure.md](../research/rs-10-shared-exposure.md)
- [ADR 0006](0006-product-independence.md)
- [ADR 0014](0014-ledger-postgres-vs-formance.md)
- [ADR 0015](0015-agent-enforcement-swig-vs-vault.md)
- [ADR 0016](0016-recurring-subscriptions-vs-custom.md)
- [ADR 0017](0017-routing-hyperswitch-vs-go.md)
- [ADR 0018](0018-agent-payment-protocols.md)
- [ADR 0019](0019-mcp-server-design.md)
- [ADR 0025](0025-build-vs-buy-gate.md)
- [ADR 0040](0040-direct-payment-intent-rail.md)
- [ADR 0046](0046-kora-fee-payer-relayer.md)
- [ADR 0047](0047-payment-channels-metered-sessions.md)
- [ADR 0049](0049-agent-control-solana-rpc-client.md)
- [ADR 0050](0050-lean-formal-proofs.md)
- [ADR 0051](0051-sbpf-v3-for-devnet-deploys.md)
- [ADR 0052](0052-payment-routing-engine.md)
