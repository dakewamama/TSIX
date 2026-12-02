# 0018. Agent payment protocols: Pay Kit reuse versus own x402 facilitator; AP2 deferred

- Status: Proposed (decided by RS-04)
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Alex
- Roadmap issue: RS-04

## Context

Agents increasingly pay over HTTP 402 (x402 v2, Solana supported). Pay Kit offers SDKs for x402, MPP and AP2; Pay CLI exposes MCP payments but its permission policy fails closed for stateful sessions. Third-party x402 facilitators expect a plain `TransferChecked` from the payer and will likely reject a payment executed by a program on behalf of a vault.

## Decision

Pending RS-04. Default direction:
- Reuse Pay Kit client interfaces where they preserve protocol semantics.
- If payments through TSIX enforcement programs are rejected by external facilitators, payments-core acts as its own x402 facilitator (`/verify`, `/settle`, `/supported`), mapping each settlement to a payment intent (X-01).
- AP2 is deferred until its status is verified; request formats are reused where possible.

## Alternatives considered

- Build every protocol client ourselves: duplicated effort without a demonstrated gap (spec).
- Depend only on external facilitators: likely incompatible with program-enforced payments.

## Consequences

- MCP `pay_x402_resource` depends on this decision.
- Accepted when RS-04 closes.

## References

- docs/architecture/system-design.md sections 0.3 and 5
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Solana payment and agent interfaces
