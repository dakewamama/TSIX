# 0021. Idempotency semantics

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Dake
- Roadmap issue: PC-05

## Context

Network retries are normal for agents and merchants. Duplicate payment creation or duplicate submission is unacceptable.

## Decision

- Every mutating endpoint requires an `Idempotency-Key` header.
- Keys are stored per account with a request hash, lock time, recovery point and the stored response, for 24 hours.
- Same key and same body replays the stored response; a different body returns 422; a key still in progress returns 409.
- External side effects run in jobs with deterministic downstream keys (for example a UUIDv5 of attempt and operation).
- On-chain: persist the signature before broadcast; rebroadcast the same signed transaction; rebuild only after the blockhash expires with no landed signature.
- On-chain uniqueness is enforced by PDAs (capstone receipt per owner and payment ID).

## Alternatives considered

- Best-effort deduplication by request content: misses legitimate repeats and allows accidental duplicates.

## Consequences

- Clients must generate keys; SDKs do this by default.
- Applies to both payments-core and agent-control.

## References

- docs/architecture/system-design.md section 5
- ADR 0013
