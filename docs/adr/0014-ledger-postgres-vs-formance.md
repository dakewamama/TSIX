# 0014. Ledger: Postgres double-entry versus Formance

- Status: Proposed
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Dake
- Roadmap issue: RS-07

## Context

The spec says to compose existing accounting infrastructure before building. Formance offers a double-entry ledger, payment connectors and reconciliation. The fallback design is a Postgres double-entry ledger inside payments-core.

## Decision

Use the Postgres double-entry ledger for the MVP. [RS-07](../research/rs-07-formance-ledger.md) verified that Formance reproduced the observed settlement and handled duplicate deliveries. It also showed that an application rollback leaves an already committed Formance posting in place. Keep each ledger posting, payment state transition and follow-up job in the same Payments Core database transaction.

- Append-only `ledger_entries` with a deferred constraint trigger that checks entries sum to zero per transaction and mint; UPDATE and DELETE revoked.
- Accounts: merchant_pending, merchant_available, payer_clearing, ramp_in_transit, fees, swap_slippage.
- Confirmed events post to pending; finalized moves to available; reversals are new transactions.
- The ledger mirrors funds held elsewhere and never holds funds.

## Alternatives considered

- Formance offers mature postings and idempotency. An integration would use asynchronous delivery and reconciliation between the application transaction and the ledger transaction.
- A PostgreSQL ledger keeps the atomic boundary within the existing service and adds responsibility for ledger invariants and operational tooling.

## Consequences

- PC-06 implements the selected ledger after the team accepts this decision.
- Revisit Formance if payment state can tolerate asynchronous posting and the team has tested outbox recovery and reconciliation.

## References

- docs/architecture/system-design.md sections 0.3 and 5
