# 0016. Recurring payments: Solana Subscriptions versus custom SubVault and SubAuthority

- Status: Proposed (decided by RS-02)
- Date: 2026-12-08
- Deciders: Dake, Alex, Jeremy
- Owner: Jeremy
- Roadmap issue: RS-02

## Context

Recurring billing on Solana is constrained by one delegate per token account. Solana Subscriptions (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`) provides non-custodial `SubscriptionAuthority` PDAs (`u64::MAX` SPL Token / Token-2022 delegate per `(user, mint)`) together with `FixedDelegation`, `RecurringDelegation`, and `Plan` / `SubscriptionDelegation` PDAs. The custom fallback in `docs/architecture/system-design.md` section 4 was prefunded `SubVault` plus `SubAuthority` inside `tsix_payments`.

[RS-02](../research/rs-02-subscriptions.md) pinned the program to `solana-foundation/subscriptions@364a419` (`program-v0.5.0`, the commit upstream records for the deployed binary, which reports `0.5.0-beta.1`) and exercised the deployed devnet program `De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44` in local Surfpool forks of devnet (`surfpool 1.5.0` and `1.6.1`). The Surfpool signatures are local and cannot be checked by others; the devnet program authority, last deployed slot and binary hash were read from devnet and are recorded in the spike. It verified simultaneous coexistence of Fixed, Recurring, and Plan Subscription delegations on one ATA, per-period Unix-clock allowance enforcement and rollover, `Plan` owner-keyed `destinations` and `pullers` authorization, Anchor-compatible self-CPI event emission, unilateral `CancelSubscription` (end-of-period grace) versus dual-signed `CancelSubscriptionNow` (immediate expiry), `RevokeSubscriptionAuthority`, and clean failure (`0x4`) without state corruption when a foreign delegate overwrites the ATA delegate.

## Decision

Adopt Solana Subscriptions (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`, MIT license, targeting deployed `0.5.0` program semantics, TS SDK `@solana/subscriptions@0.6.0-beta.1`, Rust crate `subscriptions 0.5.0`) via an adapter in `PP-03` and `PC-17`, and drop the custom `SubVault` and `SubAuthority` components from `tsix_payments` for MVP:

- Use `SubscriptionAuthority` plus `Plan` / `SubscriptionDelegation` (for merchant SaaS plans) and `FixedDelegation` / `RecurringDelegation` (for P2P or custom recurring limits) on SPL Token and Token-2022 mints (including Transfer Hooks via `TransferContext`).
- Keep each billing agreement modeled separately from every scheduled collection in `payments-core` (`PC-17`), with `payments-core` running its River periodic keeper job as an authorized `Plan` `puller`. `PC-17` enforces exact invoice frequency and dunning transitions (`active -> past_due -> canceled`, handling external SPL delegate overwrites and prompting re-approval), bounded on-chain by `PlanTerms`.
- Surface cancellation semantics explicitly in `PC-17` and SDK helpers: unilateral `CancelSubscription` ends renewals at the end of the active billing period (`expires_at_ts`), dual-signed `CancelSubscriptionNow` stops pulls immediately with merchant approval, and `RevokeSubscriptionAuthority` revokes ATA delegation immediately across the `(subscriber, mint)` pair.
- Ingest Solana Subscriptions Anchor-compatible self-CPI events (`EVENT_IX_TAG` `0x1d9acb512ea545e4`) in `chain-indexer` (`IX-01` / `IX-02`).
- Verify reproducible build provenance (`solana-verify`) of the deployed Solana Subscriptions binary before mainnet readiness (`X-07`).

## Alternatives considered

| Option | Why not |
|---|---|
| Custom `SubVault` and `SubAuthority` in `tsix_payments` | Duplicates MIT-licensed, three-times Cantina-audited delegation, plan immutability, Token-2022 `TransferContext`, and self-CPI event primitives already live on devnet, and adds major program audit surface. Revisit only if third-party permissionless keeper fee splits or prefunded escrow isolation become strict MVP requirements. |
| Use Swig `TokenRecurringLimit` for merchant subscriptions | Swig is slot-windowed rather than Unix-clock metered, lacks immutable merchant `Plan` registries with subscriber term snapshots (`PlanTerms`), requires funds to sit in a Swig smart wallet instead of a subscriber's existing ATA, and brings AGPL-3.0 / `solana-sdk 4.0.1` Rust constraints (`ADR 0015`). Swig wallets remain compatible as subscribers via `SubscriptionAuthority`. |

## Consequences

- Positive: Avoids writing and auditing custom `SubVault` / `SubAuthority` instructions inside `tsix_payments` (`PP-03`), gains native Token-2022 Transfer Hook support (`TransferContext`) and typed self-CPI indexer events, and integrates cleanly with TSIX's `@solana/kit@8.6.0` and Solana v3 Rust workspace under the MIT license.
- Negative: No native on-chain keeper fee split (`payments-core` runs the default keeper in `plan.pullers`); partial pulls up to `amount_per_period` are permitted by the program so `payments-core` must guard against duplicate intra-cycle collection attempts; unilateral `CancelSubscription` allows pulls until current period end unless `CancelSubscriptionNow` or `RevokeSubscriptionAuthority` is used.
- Follow-up issues: `PP-03` (#66), `PC-17` (#61), `RS-12` (#44), `X-07` (#104).

## References

- Selection gate record: [docs/research/rs-02-subscriptions.md](../research/rs-02-subscriptions.md)
- [docs/architecture/system-design.md](../architecture/system-design.md) sections 0.3 and 4
- [ADR 0015](0015-agent-enforcement-swig-vs-vault.md) (Agent enforcement: Swig vs vault)
- [ADR 0025](0025-build-vs-buy-gate.md) (Build-versus-buy selection gate)
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Recurring payments and subscriptions
