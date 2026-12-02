# 0008. Capstone program scope and co-signed payment model

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Jeremy
- Roadmap issue: CP-01

## Context

The two-week capstone must prove one small on-chain contribution. The spec fixes the scope: register an agent, review the exact transaction, obtain owner and agent signatures, transfer a test token and verify it against a receipt.

## Decision

Build one Anchor program, `tsix_agent_payments`, exactly as specified:
- IX-01 `register_agent(agent)`: owner signs; creates `AgentRegistration` PDA `["agent", owner, agent]`. Refuses self-registration and duplicates (REQ-01 to REQ-04).
- IX-02 `execute_payment(payment_id, merchant, amount, expires_at)`: owner and agent both sign the same message. Validates registration, the fixed test mint (pinned through build configuration), source and destination ownership, non-zero amount, expiry, self-payment, balance and unused payment ID. Creates `PaymentReceipt` PDA `["receipt", owner, payment_id]` and performs `TransferChecked` in the same transaction (REQ-05 to REQ-17).
- REQ-18 invariant (no receipt without its transfer) is verified by fuzzing.
- No update or close instructions for either account.

Owner co-signature on the exact message is the approval mechanism; a preview-only approval was explicitly rejected in the spec's red-team review.

## Alternatives considered

- Starting with the Phase 2 vault (budgets, sessions, delegation): out of the capstone scope and depends on M2 build-versus-buy spikes.
- Preview-only approval saved by the app: gives the program no proof the owner authorized those terms.

## Consequences

- The capstone proves co-signed execution and receipts, which carry forward into the platform's approval and execution receipt designs.
- Budgets, revocation, MCP, routing and ramps stay out of M1.

## References

- docs/architecture/system-design.md section 0.1
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Section 1 Program specification
