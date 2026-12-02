# 0017. Routing: Hyperswitch versus the Go routing engine

- Status: Proposed (decided by RS-06)
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Dake
- Roadmap issue: RS-06

## Context

Payment routing compares asset, network, recipient type, cost, expiry and provider health. Hyperswitch provides routing and connector infrastructure with independently usable components.

## Decision

Pending RS-06. Go fallback:
- A `Route` interface (Quote, Build, Status) with direct, swap (Jupiter Swap v2 `/build` on mainnet, mock on devnet) and ramp (Circle Mint) routes.
- Ranking by fee, expected slippage and provider health with per-provider circuit breakers; quotes expire in about 30 seconds.
- An unavailable quote is distinct from a failed transaction, and an ambiguous payment is never retried elsewhere until reconciled (spec).

## Alternatives considered

- Hyperswitch module: mature connectors; may be heavy and card-centric; ramp coverage must be verified independently.
- Go engine: small and fitted to stablecoin rails; we own provider adapters.

## Consequences

- PC-13 implements the selected option.
- Accepted when RS-06 closes.

## References

- docs/architecture/system-design.md sections 0.3 and 5
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Routing and provider selection
