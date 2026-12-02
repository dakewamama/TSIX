---
paths:
  - "contracts/**"
  - "sdks/**"
  - "services/payments-core/api/**"
---

# API and event contracts

- `contracts/` is the source of truth. Change the contract before the implementation, in the same PR.
- OpenAPI 3.1 using only features supported by oapi-codegen, `@hey-api/openapi-ts` and openapi-python-client.
- Amounts: `type: string`, `pattern: "^[0-9]+$"`, with a sibling mint or asset field.
- Every POST documents a required `Idempotency-Key` header and the 409 and 422 replay responses.
- Errors use one shared problem shape (`application/problem+json`).
- Event schemas in `contracts/events/` carry `type`, `version`, `id`, `occurred_at` and a `data` object.
- Breaking changes need a new path version and an ADR. Additive changes are fine within a version.
- Run `mise run gen` and `mise run lint` after editing.
