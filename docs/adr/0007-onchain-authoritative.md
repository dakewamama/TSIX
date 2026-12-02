# 0007. On-chain state is authoritative; off-chain mirrors and approvals are not proof

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Team
- Roadmap issue: F-06

## Context

The spec states that an off-chain approval or ledger entry is not proof of on-chain enforcement, and that an unresolved transfer must not be reported as failed because a request timed out. Services keep copies of policy and payment state for speed.

## Decision

- On-chain accounts are the source of truth for registrations, policies, receipts and balances. Postgres copies are mirrors tagged with the slot they reflect.
- A mirror that is stale beyond a threshold is refreshed from RPC before a decision.
- Approvals that matter are signatures on the exact transaction message (capstone co-signing) or on-chain approval accounts, never an app-side flag.
- Payment outcomes move through confirmed and finalized; a timed-out request is unresolved, not failed. An ambiguous payment is never retried on another provider until its first outcome is reconciled.
- Rails that cannot enforce a limit on-chain are excluded from the shared budget guarantee and documented as such.

## Alternatives considered

- Database as source of truth with periodic chain sync: a compromised or buggy backend could authorize spending the chain never agreed to.

## Consequences

- Pre-checks may disagree with the chain; the chain wins and the mismatch is logged.
- Reconciliation must handle forks and late finality.

## References

- docs/architecture/system-design.md sections 0.4, 5 and 6
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Boundary
