# RS-06 Hyperswitch routing and connectors selection gate

- Issue [#38](https://github.com/dakewamama/TSIX/issues/38)
- Decision [ADR 0052](../adr/0052-payment-routing-engine.md) (supersedes [ADR 0017](../adr/0017-routing-hyperswitch-vs-go.md))
- Recorded 2026-12-14

## Provenance

| Component | Version | Pinned source | License |
|---|---|---|---|
| Hyperswitch workspace (`juspay/hyperswitch`) | `v1.131.0` (published 2026-11-25) | [`juspay/hyperswitch@6eaaaa2f`](https://github.com/juspay/hyperswitch/tree/6eaaaa2f42831ffe57931a3ab175397a24afb413) | Apache-2.0 |
| Hyperswitch `main` HEAD inspected | `2026-12-14` | [`juspay/hyperswitch@3b8c0d53`](https://github.com/juspay/hyperswitch/tree/3b8c0d53fd9c4e2852961f077633b3bd150ba3a1) | Apache-2.0 |
| Static routing DSL crate (`euclid`) | `0.1.0` (workspace member at `v1.131.0`) | [`crates/euclid/Cargo.toml`](https://github.com/juspay/hyperswitch/blob/6eaaaa2f42831ffe57931a3ab175397a24afb413/crates/euclid/Cargo.toml) | Apache-2.0 |
| Connector crate (`hyperswitch_connectors`) | `0.1.0` (workspace member at `v1.131.0`) | [`crates/hyperswitch_connectors/src/connectors`](https://github.com/juspay/hyperswitch/tree/6eaaaa2f42831ffe57931a3ab175397a24afb413/crates/hyperswitch_connectors/src/connectors) | Apache-2.0 |

Network and program note: Hyperswitch is an off-chain Rust payment orchestration server and crate workspace, so it has no Solana program ID. TSIX evaluated it against `services/payments-core` (Go 1.25, PostgreSQL 16, River), the shared event contracts (`contracts/events/payment-intent.schema.json`, `provider-quote.schema.json`, `execution-receipt.schema.json`), and TSIX's target Solana stablecoin rails (USDC, USDT, USDG, Jupiter Swap v2, and Circle Mint).

## Evaluation criteria

### 1. Deployment footprint

- **Full Hyperswitch server (`router`):** `juspay/hyperswitch` at `v1.131.0` is a 40+ crate Rust monorepo (`router`, `scheduler`, `drainer`, `storage_impl`, `redis_interface`, `diesel_models`, `hyperswitch_connectors`, `euclid`, `kgraph_utils`, and supporting crates). Running `hyperswitch-server` requires its own PostgreSQL schema/migrations and Redis (`redis_interface`), plus optional `hyperswitch-web` and background scheduler/drainer processes. Adding it to TSIX's Docker Compose and Fly.io topology introduces a second stateful orchestration tier and Redis dependency that TSIX does not otherwise need.
- **Smallest usable crate (`euclid`):** Inspecting `crates/euclid/Cargo.toml` at `v1.131.0` confirms `euclid` ("DSL for static routing") is not a standalone Go-consumable or self-contained package. It depends via workspace path dependencies on five internal Hyperswitch crates: `common_enums`, `common_utils`, `euclid_macros`, `router_derive`, and `hyperswitch_constraint_graph`. Calling it from Go `services/payments-core` would require either a separate Rust sidecar RPC service or a CGO/WASM bridge (`euclid_wasm`), breaking `payments-core`'s single static Go binary model and adding cross-language serialization overhead.

### 2. Solana, USDC, USDT, USDG, and ramp coverage

Inspecting `crates/hyperswitch_connectors/src/connectors` at `v1.131.0` (`6eaaaa2f`) shows that Hyperswitch's connector catalog is card- and fiat-PSP-centric:

| Required TSIX rail / provider | Present in `hyperswitch_connectors` (`v1.131.0`) | Notes |
|---|---|---|
| Solana direct SPL Token / Token-2022 (`USDC`, `USDT`, `USDG`) | No | No Solana RPC, SPL Token, or Token-2022 transfer-hook connector |
| Jupiter Swap v2 (`/build` atomic swap + pay) | No | No DEX or Solana swap aggregator connector |
| Circle Mint (`ramp_in` / `ramp_out`) | No | No Circle Mint connector |
| Other stablecoin ramps (Bridge, Paxos, MoonPay, Transak) | No | Not present in `crates/hyperswitch_connectors/src/connectors` |
| Crypto checkout connectors | Partial (`bitpay`, `coinbase`, `coingate`, `cryptopay`) | Hosted crypto checkout flows; none provide non-custodial Solana SPL/Token-2022 settlement or Circle Mint treasury ramps |

In addition, Hyperswitch's domain enums (`common_enums`) model money around ISO-4217 currency symbols and card payment methods, whereas TSIX [ADR 0005](../adr/0005-money-representation.md) forbids using currency symbols as identifiers and requires every amount to travel as integer base units paired with `(asset, network)` where `asset` is the canonical mint address.

### 3. Idempotency and fail-closed guarantees

TSIX [ADR 0021](../adr/0021-idempotency-semantics.md), `AGENTS.md`, and `contracts/events/execution-receipt.schema.json` enforce three hard invariants:
1. Payment intent transitions, route attempt creation, and River job enqueues commit atomically in one PostgreSQL transaction (`InsertTx`).
2. An unavailable quote is distinct from a failed payment.
3. An unresolved, timed-out, or provisional payment is never retried on another provider until its first outcome is reconciled.

Hyperswitch's routing and retry model is designed for synchronous card authorization declines, where failing over immediately from PSP A to PSP B is normal. Putting Hyperswitch behind an HTTP boundary from `payments-core` recreates the exact cross-store atomicity gap identified in [RS-07](rs-07-formance-ledger.md): a network timeout or local Postgres rollback after calling Hyperswitch leaves an ambiguous downstream attempt outside `payments-core`'s transactional boundary.

### 4. Operational complexity

Adopting Hyperswitch for routing requires maintaining a Rust sidecar (or fork of 6+ workspace crates), Redis, a second database schema, connector configuration sync, and upstream security updates across dozens of unused card connectors, while still writing 100% of TSIX's actual providers (Solana direct/program, Jupiter Swap v2, Circle Mint) from scratch. By contrast, a focused `internal/routing` Go package inside `services/payments-core` has zero extra runtime dependencies, shares the existing PostgreSQL transaction and River queue, and maps directly to TSIX's `ProviderQuote` and `ExecutionReceipt` schemas.

## Runnable test evidence

Routing selection and fail-closed failover invariants are verified by [`tools/scripts/test/rs06-routing.test.mjs`](../../tools/scripts/test/rs06-routing.test.mjs):

```sh
node --test tools/scripts/test/rs06-routing.test.mjs
```

| Invariant tested | Expected behavior | Result |
|---|---|---|
| Exact `(asset, network)` mint matching | Rejects symbol-only asset strings (e.g. `USDC`), mismatched mint addresses, and mismatched networks | Pass |
| Quote validity and revision binding | Rejects expired quotes (`valid_until <= now`), mismatched `intent_id` or `intent_revision`, and under-delivering `receive_amount` | Pass |
| Deterministic integer ranking | Ranks eligible quotes by `BigInt` total cost (`fee_amount + expected_slippage_amount`), prefers `closed` over `half_open` circuit breakers, breaks ties lexically by `provider`, excludes `open` providers | Pass |
| Unavailable quote separation | Returns `quote_unavailable` without marking the payment intent as failed | Pass |
| Fail-closed on ambiguous state | Refuses routing or provider failover if any prior attempt is `unresolved`, `provisional`, `confirmed`, or `finalized` | Pass |
| Safe failover on verified failure | Allows failover to the next ranked healthy provider only when all prior attempts have verified terminal `failed` outcomes, preserving intent amount and mint | Pass |

## Not verified

- Hyperswitch `router` (`v1.131.0`) was not compiled or deployed locally in Docker Compose; workspace structure, `euclid` dependencies, and `hyperswitch_connectors` coverage were verified directly against the pinned GitHub repository (`6eaaaa2f` / `3b8c0d53`).
- Throughput and latency benchmarks comparing `euclid` rule evaluation against a Go selector were not run, because missing connector coverage and cross-store failover semantics already disqualify Hyperswitch for TSIX's MVP rails.

## Implication for Payments Core

Build a focused Go routing engine in `services/payments-core/internal/routing` (tracked by `PC-13`) instead of adopting Hyperswitch. Keep provider integrations behind narrow `RouteProvider` and `RampProvider` interfaces so direct Solana settlement, Jupiter Swap v2, Circle Mint, and future ramps share one transactional attempt log and circuit-breaker state inside `payments-core`.
