# 0014. Ledger: Postgres double-entry versus Formance

- Status: Proposed (decided by RS-07)
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Dake
- Roadmap issue: RS-07

## Context

The spec says to compose existing accounting infrastructure before building. Formance offers a double-entry ledger, payment connectors and reconciliation. The fallback design is a Postgres double-entry ledger inside payments-core.

## Decision

Pending RS-07. Candidate default if Formance is rejected:
- Append-only `ledger_entries` with a deferred constraint trigger that checks entries sum to zero per transaction and mint; UPDATE and DELETE revoked.
- Accounts: merchant_pending, merchant_available, payer_clearing, ramp_in_transit, fees, swap_slippage.
- Confirmed events post to pending; finalized moves to available; reversals are new transactions.
- The ledger mirrors funds held elsewhere and never holds funds.

RS-07 must record repository, license, pinned version and runnable evidence (ADR 0025), and compare ledger entries with verified settlement.

## Alternatives considered

- Formance: less code to own; adds a service and its own data store, and must prove it fits same-transaction job semantics.
- Postgres ledger: full control and one data store; more code and tests to own.

## Consequences

- PC-06 implements whichever option RS-07 selects.
- This ADR moves to Accepted when RS-07 closes.

## References

- docs/architecture/system-design.md sections 0.3 and 5
