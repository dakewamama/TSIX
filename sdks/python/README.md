# TSIX Python SDK

## Generated clients

Run `mise run gen` to regenerate the Agent Control and Payments API clients under `tsix._generated`. Use `tsix._generated.agent_control.AuthenticatedClient` with a registry token for registration. Use `tsix._generated.agent_control.Client` with the signed proof headers for agent identity requests. Payments exposes its current health and readiness operations through `tsix._generated.payments.Client`.

## Payment intent creation

Use `tsix.payments.create_payment_intent` or `create_payment_intent_async` with an authenticated Payments client. Each call with an omitted `idempotency_key` starts a new operation with a UUID. For a request that may need to be retried, persist a key before sending it and pass the same key and body after a timeout or other ambiguous result.

You can retry with a new client using the same merchant credentials, key, and request body. The API contract specifies a replay of the original result after completion and a `409` while the first request is in progress. After a `409`, keep the key and retry the same body. A `422` with `idempotency_mismatch` means the key was used with a different body. The SDK test simulates the completed response. Devnet verification depends on [Payments Core #53](https://github.com/dakewamama/TSIX/issues/53).

## Token amounts

Construct `Money(amount, mint)` with a decimal string or integer and the Base58 Solana mint. `to_json()` returns the amount as a decimal base-unit string with its mint.

## Agent Control requests

Pass the uppercase HTTP method, exact percent-encoded path and query, raw body bytes and an Ed25519 signing callback to `sign_agent_request`. The callback receives the message bytes and returns a 64-byte signature. Add the returned headers to the same request. Generate fresh headers for each retry and disable automatic redirects in the HTTP client.

## Webhook deliveries

Pass the raw delivery bytes, original header mapping and endpoint's `whsec_` secret to `verify_webhook` before parsing the body. Use the authenticated `webhook-id` to deduplicate accepted deliveries. Verification accepts Standard Webhooks v1 HMAC-SHA256 signatures and timestamps within five minutes of the receiver clock.

## OpenAI Agents SDK tools

Install the `tsix[openai-agents]` extra and pass an authenticated Payments client to `tsix.openai_agents.payment_tools`. The default list holds the read-only `get_payment_status` tool. Pass a `PaymentRequestPolicy` to add `create_payment_request`. The policy fixes the destination, network, expiry and the allowed mints with a maximum base-unit amount for each. The model supplies only the amount, an allowed mint, an optional purpose and an explicit `idempotency_key`. A retry with the same key and arguments sends the original body again. The tools validate every argument before a request and return fixed messages instead of upstream error details.

The example agent in `examples/openai_agents_payments.py` runs from the repository root:

1. Set `TSIX_PAYMENTS_BASE_URL` to an HTTPS or loopback HTTP Payments endpoint and `TSIX_PAYMENTS_TOKEN` to a merchant key. Status reads need the `intents:read` scope.
2. To allow payment requests, also set `TSIX_PAYMENT_DESTINATION`, `TSIX_PAYMENT_MINT` and `TSIX_PAYMENT_MAX_AMOUNT`. The key then also needs `intents:write`.
3. Set `OPENAI_API_KEY` and run `uv run --all-packages python sdks/python/examples/openai_agents_payments.py "What is the status of pi_123?"`.

The example disables Agents SDK tracing so payment data is not exported. Importing the example or building its agent does not need an OpenAI key.
