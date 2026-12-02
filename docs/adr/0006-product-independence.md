# 0006. Product independence through standard payment requests and shared records

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Team
- Roadmap issue: F-11

## Context

The spec requires the payment service and the spending-control service to work independently, while allowing authorized agents to pay through the payment infrastructure. Tight coupling (shared database, private APIs) would make either product impossible to sell alone.

## Decision

- payments-core and agent-control each own a separate database. No cross-database queries.
- agent-control calls payments-core only through the public OpenAPI with a restricted API key, exactly like a merchant.
- The link between the products is a standard payment request (Solana Pay transfer request, or x402 payment requirements) plus the six versioned shared records from the spec: payment intent, provider quote, authorization decision, financial commitment, execution receipt, reconciliation record. These live as JSON Schemas in `contracts/events/`.
- On-chain, any call from an agent enforcement program into a payments program goes through a program-ID allowlist, never a crate dependency.
- chain-indexer is shared platform infrastructure that only delivers signed events and holds no business logic.

## Alternatives considered

- One combined service: simpler, but breaks the independence requirement.
- Shared database with schemas per product: hidden coupling through joins and migrations.

## Consequences

- Each product can be deployed, versioned and demoed alone (spec flows A and B).
- Flow C (agent pays through the shared service) is an end-to-end test across public interfaces (AP-01).
- Some duplication (each service tracks its own view of a payment) is intended.

## References

- docs/architecture/system-design.md sections 0.4 and 3
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Shared service contracts
