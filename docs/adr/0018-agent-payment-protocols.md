# 0018. Agent payment protocols: Pay Kit reuse versus own x402 facilitator; AP2 deferred

- Status: Proposed (decided by RS-04)
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Alex
- Roadmap issue: RS-04

## Context

Agents can pay for HTTP resources with x402 v2. The [RS-04 selection gate](../research/rs-04-pay-kit.md) tests Pay CLI's direct SPL transfer and reviews the pinned SDKs. Pay CLI's MCP policy handles one-shot payments and checks deposits and payout recipients for operator-signed MPP sessions. It refuses MPP subscriptions when permissions are enabled. TSIX still needs its own enforcement of budgets, approvals and delegated authority.

## Decision

- Reuse Pay Kit client interfaces for challenge selection and exact payment transport where adapters preserve the protocol wire contract. Keep Pay CLI as a sandbox reference tool. TSIX policy and on-chain restrictions remain authoritative.
- Keep an external facilitator for compatible direct transfers. X-01 must test the actual program-mediated transaction. If the selected external facilitator rejects that transaction shape, implement a TSIX facilitator only if it can retain x402 verification and settlement semantics, with `/verify`, `/settle` and `/supported` mapped to TSIX payment intents.
- Defer AP2 and stateful TSIX payment modes until mandate and shared exposure evidence is available. AP-04 and AP-06 continue through the TSIX public APIs.

## Alternatives considered

- Build every protocol client ourselves: duplicated effort without a demonstrated gap (spec).
- Require an external facilitator for every transaction shape: the reviewed exact verifier expects a direct SPL transfer. Program-mediated compatibility still needs X-01 evidence.

## Consequences

- MCP `pay_x402_resource` depends on this decision.
- This spike installs no TSIX runtime dependency. Reuse and facilitator implementation remain subject to the normal review and adoption gate.

## References

- docs/architecture/system-design.md sections 0.3 and 5
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Solana payment and agent interfaces
