# 0005. Money representation

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Team
- Roadmap issue: F-11

## Context

Floating point errors, missing asset identifiers and confusing a currency symbol with a mint are classic payment bugs. The spec requires integers in the smallest unit with the mint and network identified. USDC, USDT and USDG can have different token programs and extensions.

## Decision

- Amounts are integers in base units: `u64` on-chain, `BIGINT` (or `NUMERIC(20,0)` where u64 range is needed) in Postgres, and decimal strings in JSON.
- An amount never travels without its asset (mint address) and network. Human symbols such as "USDC" are display only.
- Decimals come from the mint, never from a constant.
- A `Money` type in each SDK refuses floats.
- Cross-mint agent budgets (Phase 2 candidate) are normalized to 6-decimal USD micro-units, which assumes a 1:1 peg between allowlisted stablecoins. This assumption is explicit and is removed by a depeg circuit breaker (X-06).

## Alternatives considered

- Decimal or float types in JSON: precision loss in JavaScript clients.
- Symbol-based assets: ambiguous across networks and mirror mints.

## Consequences

- Lint rules and the path-scoped `money` rule reject floats in payment code.
- Every schema field for an amount has a sibling asset field.
- Budget normalization needs revisiting before mainnet.

## References

- docs/architecture/system-design.md section 9
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Asset amounts
