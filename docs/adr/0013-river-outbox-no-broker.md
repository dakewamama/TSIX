# 0013. River jobs and transactional outbox instead of a message broker

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Dake
- Roadmap issue: PC-07

## Context

Payment side effects (provider calls, webhooks, chain submissions) must happen exactly once relative to state changes. A separate broker adds a stateful system to run on Fly.io for a team of three.

## Decision

- Handlers write state and enqueue River jobs in one Postgres transaction (`InsertTx`).
- External calls run only inside jobs with deterministic downstream idempotency keys.
- Domain events are written to an outbox table in the same transaction and relayed by a River job; `LISTEN/NOTIFY` keeps latency low.
- chain-indexer delivers events to each service through signed HTTP ingest endpoints that dedupe on signature and instruction index.

## Alternatives considered

- NATS JetStream: another stateful machine with little to carry at MVP scale. Remains an upgrade path behind the relay.
- Temporal: several services or a paid cloud.
- Restate: a second durable store that can drift from the ledger.

## Consequences

- One stateful dependency (Postgres) for payments.
- Fan-out to many consumers later requires swapping the relay, not producers.

## References

- docs/architecture/system-design.md sections 2 and 5
