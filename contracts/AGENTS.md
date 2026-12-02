# contracts

Source of truth for every API and event shape. Code is generated from here.

## Layout

- `openapi/payments.v1.yaml`: payments-core public API (owner: Dake).
- `openapi/agent-control.v1.yaml`: agent-control public API (owner: Alex).
- `events/*.schema.json`: webhook and indexer payloads, including the six spec records (payment intent, provider quote, authorization decision, financial commitment, execution receipt, reconciliation record).

## Rules

- OpenAPI 3.1, stick to features oapi-codegen, hey-api and openapi-python-client all support.
- Amounts are strings of digits (`pattern: "^[0-9]+$"`) paired with a mint or asset and network field. Never `number`.
- Every POST documents the `Idempotency-Key` header.
- Version in the path (`/v1`). Breaking changes need a new version and an ADR.
- After any change run `mise run gen` and commit the regenerated code in the same PR. CI runs `gen:check`.
- Lint with Spectral (`mise run lint`).
