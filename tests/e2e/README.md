# Cross-system tests

End-to-end tests that verify TSIX Payments and TSIX Agent Controls interoperate only through their public interfaces (AP-01).

## Running

```bash
node --test tests/e2e/agent-pays-merchant.test.mjs
```

## Coverage

- `agent-pays-merchant.test.mjs`:
  - **Spec Flow C end-to-end:** creates a payment intent in Payments Core (`POST /v1/payment_intents`), executes it through Agent Control with Ed25519 request authentication and idempotency (`POST /v1/organizations/{org}/agents/{agent}/executions`), delivers Standard Webhooks v1 HMAC-SHA256 signed `confirmed` and `finalized` settlement events to Payments Core (`POST /internal/chain-events`) with duplicate delivery checks, and verifies `GET /v1/payment_intents/{intent_id}` reaches `succeeded` with the exact signature from the execution receipt.
  - **Database and product isolation invariant:** verifies `deploy/` configs, migrations, and service source trees keep `payments-core` (`PAYMENTS_CORE_DATABASE_URL`, `payments` DB) and `agent-control` (`AGENT_CONTROL_DATABASE_URL`, `agents` DB) isolated with no shared database or cross-service private imports.
