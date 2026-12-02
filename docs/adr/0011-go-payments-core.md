# 0011. Go for payments-core

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Dake
- Roadmap issue: PC-01

## Context

payments-core is I/O bound: provider APIs, webhooks, job scheduling, reconciliation and a REST API. It needs strong typing for ledger code, simple concurrency and cheap deployment on Fly.io.

## Decision

Write payments-core in Go 1.25 with chi and oapi-codegen (strict server), sqlc with pgx v5, River for durable jobs, golang-migrate for migrations and slog plus OpenTelemetry. Bounded contexts (merchants, intents, ledger, routing, ramps, subscriptions, settlement, recon, webhooks, compliance) are packages inside one deployable.

## Alternatives considered

- TypeScript (Node): weaker guarantees for ledger arithmetic and long-running workers.
- Rust: excellent, but slower iteration for integration-heavy code and the payments owner works fastest in Go.
- Microservices per context: operational load too high for three people.

## Consequences

- River gives same-transaction job enqueueing (ADR 0013).
- Transaction building in Go uses solana-go and, if viable, a Codama Go renderer (spike in CP-08 / PP-01).
- Ledger implementation may be replaced by Formance (ADR 0014).

## References

- docs/architecture/system-design.md sections 2 and 5
