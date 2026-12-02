# 0012. Rust for agent-control and chain-indexer

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Alex
- Roadmap issue: AC-01

## Context

agent-control decodes, simulates and builds transactions against TSIX programs and verifies Ed25519 request signatures. chain-indexer decodes Anchor events from Helius webhooks now and Yellowstone gRPC later.

## Decision

Both services are Rust (Tokio). agent-control uses Axum, tower layers, sqlx and utoipa. Both use the Codama-generated Rust clients, so a program account change that breaks them fails at compile time.

## Alternatives considered

- Go: would need hand-maintained account layouts.
- TypeScript: weaker for CPU-bound decoding and simulation and for strict typing of account data.

## Consequences

- Shared types with programs through `clients/` and `crates/`.
- Rust compile times in CI; mitigated by caching and path filters.

## References

- docs/architecture/system-design.md sections 2 and 6
