# 0034. Chain event consumer inboxes

- Status: Proposed
- Date: 2026-12-03
- Issue: #69 (IX-02)
- Deciders: Dake, Alex, Jeremy
- Supersedes: none

## Context

The indexer delivers chain events at least once. Each consumer needs a durable boundary before it acknowledges an event, including while ledger and policy mirror handlers are being built.

## Decision

Expose an internal webhook in each consumer. Validate the Standard Webhooks HMAC and timestamp against the raw bytes, then store one row per delivery ID in that consumer's database. Identical retries succeed. Identical IDs with different bytes are rejected. Store the raw body to retain the evidence that was accepted and preserve its exact encoding.

Agent Control runs the inbox migration through its existing SQLx migration runner. Payments Core uses pgx v5.13.0, compatible with the Go 1.25 toolchain. Its inbox migration lives under the planned PC-02 migration directory. Until that runner lands, startup applies this idempotent migration under a PostgreSQL advisory lock when the inbox is enabled.

## Consequences

- Receivers acknowledge only persisted deliveries. Each service's signing key and inbox database are independent.
- PC-10 and AC-04 apply business effects from the accepted inbox records. A confirmed event by itself does not prove final settlement.
