# 0052. Payment routing engine: Go routing engine in payments-core versus Hyperswitch

- Status: Accepted
- Date: 2026-12-14
- Deciders: Dake, Alex, Jeremy
- Owner: Dake
- Roadmap issue: RS-06 (#38)
- Supersedes: [0017](0017-routing-hyperswitch-vs-go.md)

## Context

`docs/architecture/system-design.md` section 0.3 places provider routing and connector selection behind the `RS-06` build-versus-buy gate, comparing Hyperswitch (`juspay/hyperswitch`) against a focused Go routing engine inside `services/payments-core`.

[RS-06](../research/rs-06-hyperswitch-routing.md) inspected `juspay/hyperswitch` at `v1.131.0` (`6eaaaa2f42831ffe57931a3ab175397a24afb413`, Apache-2.0 license) and `main` HEAD (`3b8c0d53fd9c4e2852961f077633b3bd150ba3a1`) across four criteria:

1. **Connector and ramp coverage:** `crates/hyperswitch_connectors/src/connectors` contains card and fiat PSPs plus four hosted crypto checkout connectors (`bitpay`, `coinbase`, `coingate`, `cryptopay`). It has zero connectors for Solana SPL Token / Token-2022 (`USDC`, `USDT`, `USDG`), Jupiter Swap v2, or Circle Mint.
2. **Deployment footprint:** Running `hyperswitch-server` adds a 40+ crate Rust service, Redis, and a separate PostgreSQL schema. Extracting only the static routing DSL crate (`euclid`) still pulls five workspace-internal Rust crates (`common_enums`, `common_utils`, `euclid_macros`, `router_derive`, `hyperswitch_constraint_graph`) with no native Go interface.
3. **Money model and fail-closed invariants:** Hyperswitch models amounts with ISO-4217 currency symbols and card-style synchronous failover. TSIX requires integer base units paired with canonical `(asset, network)` mint addresses ([ADR 0005](0005-money-representation.md)), atomic persistence of route attempts and River jobs in `payments-core`'s PostgreSQL transaction ([ADR 0013](0013-river-outbox-no-broker.md), [ADR 0021](0021-idempotency-semantics.md)), strict separation of unavailable quotes from failed payments, and fail-closed refusal to retry any `unresolved` or `provisional` attempt on another provider until reconciled.
4. **Operational complexity:** Adopting Hyperswitch adds significant infrastructure and maintenance overhead while still requiring TSIX to build every Solana and stablecoin ramp adapter from scratch.

## Decision

Reject Hyperswitch (both full server deployment and `euclid` / `hyperswitch_connectors` crate extraction) and build a focused Go routing engine inside `services/payments-core/internal/routing` (`PC-13`):

- Define a narrow `RouteProvider` interface (`Quote`, `Build`, `Status`) alongside `RampProvider` for fiat-to-stablecoin rails:
  - `direct` (`solana_direct` / `solana_program`): SPL Token and Token-2022 settlement for USDC, USDT, and USDG.
  - `swap`: Jupiter Swap v2 `/build` atomic swap-and-pay on mainnet, with `MockSwapProvider` on devnet.
  - `ramp`: Circle Mint first (`ramp_in` / `ramp_out`), extensible to additional ramp providers without changing the selector.
- Match candidate quotes strictly on canonical `(asset, network)` mint identity, `intent_id`, `intent_revision`, non-expired `valid_until` (default ~30s quote window), and `receive_amount >= intent.amount`.
- Rank eligible quotes deterministically using integer base units (`fee_amount + expected_slippage_amount`), circuit-breaker health (`closed` preferred over `half_open`, `open` excluded), and lexical provider tie-breaking.
- Persist selected quotes, route attempts, and River job enqueues in the same PostgreSQL transaction as payment intent state transitions.
- Enforce fail-closed failover:
  - Returning no eligible quotes yields `quote_unavailable` and does not mark the payment intent as failed.
  - If any prior attempt for an intent has outcome `unresolved`, `provisional`, `confirmed`, or `finalized`, the router refuses to select or execute a retry on another provider until reconciliation completes.
  - Failover to the next ranked healthy provider is allowed only after a verified terminal `failed` attempt, keeping the original intent amount and mint unchanged.

## Alternatives considered

- **Deploy Hyperswitch `router` as a sidecar:** Adds a Rust service, Redis, and a second database schema for zero Solana, Jupiter, or Circle Mint coverage, and introduces a cross-service consistency boundary for payment attempts.
- **Embed Hyperswitch `euclid` via CGO or `euclid_wasm`:** Couples Go `payments-core` to six internal Rust workspace crates and breaks the static Go binary and Windows build constraints without providing any connectors.

## Consequences

- Positive: Zero new runtime services or Redis dependencies; route selection, circuit-breaker state, and attempt persistence share `payments-core`'s PostgreSQL ACID boundary; exact compliance with TSIX money representation and fail-closed failover rules.
- Negative: TSIX owns and maintains its Go provider adapters (direct Solana, Jupiter Swap v2, Circle Mint, and future ramps) and circuit-breaker logic.
- Follow-up: `PC-13` implements `services/payments-core/internal/routing` against the invariants verified in `tools/scripts/test/rs06-routing.test.mjs`. Revisit Hyperswitch only if TSIX adds a multi-PSP card/fiat acquiring product line where its connector catalog is directly usable.

## References

- Selection gate record: [docs/research/rs-06-hyperswitch-routing.md](../research/rs-06-hyperswitch-routing.md)
- Invariant test suite: [tools/scripts/test/rs06-routing.test.mjs](../../tools/scripts/test/rs06-routing.test.mjs)
- [docs/architecture/system-design.md](../architecture/system-design.md) sections 0.3, 0.4, and 5
- [ADR 0005](0005-money-representation.md) (Money representation)
- [ADR 0013](0013-river-outbox-no-broker.md) (River jobs and transactional outbox)
- [ADR 0017](0017-routing-hyperswitch-vs-go.md) (Initial Proposed routing ADR, superseded by this record)
- [ADR 0021](0021-idempotency-semantics.md) (Idempotency semantics)
- [ADR 0025](0025-build-vs-buy-gate.md) (Build-versus-buy selection gate)
