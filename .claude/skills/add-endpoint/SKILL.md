---
name: add-endpoint
description: Add or change an HTTP endpoint in payments-core or agent-control contract-first. Use for any new route, request field or response field.
---

# Add an endpoint

1. **Contract.** Edit `contracts/openapi/payments.v1.yaml` or `contracts/openapi/agent-control.v1.yaml`. Follow `.claude/rules/contracts.md`: string amounts with a mint or asset, `Idempotency-Key` on POST, problem+json errors, `/v1` path. Add request and response examples.
2. **Lint.** `mise run lint` (Spectral).
3. **Generate.** `mise run gen`. This updates the Go strict server interface, the SDKs and the docs. Do not edit generated output.
4. **Implement.**
   - payments-core: implement the generated strict handler in the owning bounded-context package. State changes and River jobs go in one transaction.
   - agent-control: implement the Axum handler and annotate it with utoipa so the served spec matches the contract.
5. **Auth and idempotency.** Apply the scope check and the idempotency middleware for mutating routes.
6. **Tests.** Handler tests for success, validation errors, auth failures, idempotent replay (same key same body), 409 (in progress) and 422 (same key different body).
7. **SDK.** If the endpoint is agent-facing, add or update the hand-written SDK wrapper and its test.
8. Commit the contract, generated code, implementation and tests together.
