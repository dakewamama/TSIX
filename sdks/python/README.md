# TSIX Python SDK

## Token amounts

Construct `Money(amount, mint)` with a decimal string or integer and the Base58 Solana mint. `to_json()` returns the amount as a decimal base-unit string with its mint.

## Agent Control requests

Pass the uppercase HTTP method, exact percent-encoded path and query, raw body bytes and an Ed25519 signing callback to `sign_agent_request`. The callback receives the message bytes and returns a 64-byte signature. Add the returned headers to the same request. Generate fresh headers for each retry and disable automatic redirects in the HTTP client.

## Webhook deliveries

Pass the raw delivery bytes, original header mapping and endpoint's `whsec_` secret to `verify_webhook` before parsing the body. Use the authenticated `webhook-id` to deduplicate accepted deliveries. Verification accepts Standard Webhooks v1 HMAC-SHA256 signatures and timestamps within five minutes of the receiver clock.
