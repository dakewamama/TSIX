# TSIX TypeScript SDK

The SDK helpers run on Node.js 22 and use Web Crypto.

## Generated clients

Build with `pnpm --filter @tsix/sdk build`. Import operations from `@tsix/sdk/agent-control` and `@tsix/sdk/payments`. Pass a base URL for your environment, plus a Fetch implementation that signs requests when calling Agent Control's authenticated identity endpoint. Regenerate both clients from their OpenAPI contracts with `mise run gen`.

## Payment intent creation

`createPaymentIntent` generates a UUID when you omit the `Idempotency-Key` header. Each call with an omitted key starts a new operation. If a request may need to be retried, persist a key before sending it and pass it in `headers`. Reuse that key and the same body after a timeout or other ambiguous result. Supply the header once. The SDK rejects duplicate spellings that differ only in case before sending the request.

## Token amounts

Construct `new Money(amount, mint)` with a decimal string or bigint and a Base58 Solana mint. JSON serialization emits the base-unit amount as a decimal string.

## Agent Control requests

Pass a Fetch `Request` and the registered agent's Ed25519 private `CryptoKey` to `signAgentRequest`. Send the returned request directly with `fetch`. For a retry, sign the original request again to obtain a fresh nonce. The returned request rejects redirects.

## Webhook deliveries

Pass the raw delivery bytes, original `Headers`, and endpoint's `whsec_` secret to `verifyWebhook`. Call it before parsing the body, then use the authenticated `webhook-id` to deduplicate accepted deliveries. Verification accepts Standard Webhooks v1 HMAC-SHA256 signatures and timestamps within five minutes of the receiver clock.
