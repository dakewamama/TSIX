# 0032. Agent Control audit chain

- Status: Proposed
- Date: 2026-12-03
- Issue: #80 (AC-10)
- Deciders: Dake, Alex, Jeremy
- Supersedes: none

## Context

Agent Control needs a durable record of authenticated requests and changes to payment authority. Consumers need to correlate policy versions, decision reasons, approvals, settlement receipts and allowance changes without recording request credentials.

## Decision

Append audit events in the same PostgreSQL transaction as each recorded operation. Each organization has its own sequence and head. Writers lock its organization row before reading the head, so concurrent writes commit one ordered chain. Database triggers reject updates, deletes and truncation of event rows.

Hash a versioned prefix, sequence, timestamp, previous digest, agent presence and length-prefixed UTF-8 fields with SHA-256. The verifier reads a consistent snapshot and checks sequence, event digest, previous digest and the stored head. Store evidence as exact JSON object text so the digest covers the bytes written by the caller.

## Alternatives considered

| Option | Tradeoff |
|---|---|
| A single global sequence | Serializes writes across organizations. |
| Hashes without a stored head | Cannot detect a missing tail. |
| A separate log service | Requires cross-service coordination when the recorded operation commits. |

## Consequences

- Agent Control records new organization and agent registrations and successful signed requests. Idempotent retries and rejected requests create no authenticated success event.
- Later operation handlers can use the same transaction to record policy decisions, approvals, settlement and allowance evidence.
- The chain detects mismatches inside the database snapshot. Verification against a privileged rewrite of both rows and head would require an independently held checkpoint.
