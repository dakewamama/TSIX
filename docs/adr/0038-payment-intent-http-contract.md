# 0038. Payment intent HTTP contract

- Status: Proposed
- Date: 2026-12-04
- Issue: #47 (PC-03)
- Deciders: Alex
- Supersedes: none

## Decision

Define the versioned HTTP operations to create an immediate payment intent and read its latest revision. The response carries the shared payment intent fields and a separate lifecycle status. Creation uses the caller's organization and requires an `Idempotency-Key` header. The request body carries the amount as a decimal base-unit string alongside its mint and network.

Generate the strict Chi server and both SDKs from the contract. Pin `oapi-codegen/runtime` v1.8.0 for generated header and path binding on Go 1.25.4.

## Consequences

The initial server returns a typed 501 for payment intent operations. Issue #48 implements merchant authentication, #49 implements durable request idempotency, and #53 implements the payment lifecycle. SDK consumers can compile against the contract and handle the unavailable response before the payment implementation lands.
