# 0033. Durable chain event delivery

- Status: Proposed
- Date: 2026-12-03
- Issue: #69 (IX-02)
- Deciders: Dake, Alex, Jeremy
- Supersedes: none

## Context

Helius supplies raw observations. Each consumer needs signed confirmed and finalized deliveries, including after a restart or a temporary HTTP failure.

## Decision

Persist decoded observations in an indexer-owned PostgreSQL database. Verify a signature and its observed slot through Solana RPC before queueing a delivery. A first finalized observation queues both statuses. Each configured consumer gets its own queue entry and receives confirmed before finalized for each event.

Sign the exact body, message ID and attempt timestamp with Standard Webhooks HMAC-SHA256. Use distinct keys for payments-core and agent-control. Keep delivery identity stable across retries and prevent redirecting a signed request to another host.

Reuse the workspace SQLx PostgreSQL packages, reqwest with Rustls, HMAC, and SHA-256. Use bounded leases and retry delays. A successful HTTP response acknowledges delivery. A worker crash or timeout leaves the job eligible for another attempt when its lease expires.

## Consequences

- Consumers deduplicate on the message ID before applying their own side effects.
- The indexer stores decoded event facts and commitment. Its consumers own business processing, including payments-core chain ingestion in PC-10 and Agent Control's policy mirror in AC-04.
- IX-03 handles historical backfill.
