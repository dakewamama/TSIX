# 0025. Build-versus-buy selection gate

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Jeremy
- Roadmap issue: RS-12

## Context

The spec directs the team to compose existing payment protocols, wallet permissions and accounting infrastructure, and to evaluate existing implementations before introducing a new Solana program. Candidate dependencies include Swig, Solana Subscriptions, Payment Channels, Pay Kit and Pay CLI, Kora, Hyperswitch, Formance and Solana Pay.

## Decision

Before a Phase 2 component is built or a dependency adopted, a spike records:
- repository and license;
- pinned commit or release and SDK version;
- network and observed program ID where relevant;
- runnable test evidence (transaction signatures, observed state, refusal messages);
- whether the adapter preserves the original protocol's semantics;
- limitations where provenance is uncertain.

Each spike ends with an ADR (0014 to 0018 are the initial set). RS-12 consolidates decisions, updates the system design from candidate to decided and closes redundant issues.

## Alternatives considered

- Build everything custom: duplicates mature infrastructure and adds audit surface.
- Adopt tools on reputation: unverified semantics in a payments context.

## Consequences

- M3 and M4 issues depend on M2 spikes.
- Some custom designs in the system design may never be built.

## References

- docs/architecture/system-design.md section 0.3
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Integration acceptance gate
