# 0016. Recurring payments: Solana Subscriptions versus custom SubVault and SubAuthority

- Status: Proposed (decided by RS-02)
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Jeremy
- Roadmap issue: RS-02

## Context

Recurring billing on Solana is constrained by one delegate per token account. Solana Subscriptions provides fixed and recurring delegation primitives. The spec asks to compare them with Swig and a common policy before building.

## Decision

Pending RS-02. Custom fallback:
- Prefunded `SubVault` per subscriber and mint (default, no delegate).
- Optional `SubAuthority` delegate per subscriber and mint covering all their subscriptions.
- Permissionless `collect_subscription` that collects at most one cycle per call and pays a keeper fee; payments-core runs the default keeper as a River periodic job; dunning moves to past_due then canceled.

A billing agreement is always modeled separately from each collection (spec).

## Alternatives considered

- Solana Subscriptions: existing semantics and tooling; must confirm cancellation, allowance and ownership behavior of the pinned version.
- Custom program: handles the single-delegate limit explicitly; more to audit.

## Consequences

- PP-03 and PC-17 implement the selected option.
- Accepted when RS-02 closes.

## References

- docs/architecture/system-design.md sections 0.3 and 4
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Recurring payments and subscriptions
