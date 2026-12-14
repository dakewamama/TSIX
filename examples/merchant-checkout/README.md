# Reference Merchant App and Checkout Plugin (AP-09)

Minimal, zero-dependency reference integration showing how a merchant backend and browser checkout widget accept Solana devnet USDC payments through TSIX.

## Architecture

- `server.mjs`: Merchant backend that keeps `TSIX_API_KEY` and `TSIX_WEBHOOK_SECRET` strictly server-side.
  - `POST /orders`: Validates integer base-unit amounts (`Money`), enforces `Idempotency-Key` replay safety, and calls `POST /v1/payment_intents` on the TSIX Payments API.
  - `GET /orders/:id`: Returns public order and payment status for browser polling.
  - `POST /webhooks/tsix`: Verifies Standard Webhooks v1 HMAC-SHA256 signatures via `@tsix/sdk`'s `verifyWebhook`, deduplicates deliveries by `webhook-id`, and marks orders `paid` on `payment_intent.succeeded`.
- `checkout-plugin.mjs`: Browser-safe embeddable helper (`createCheckoutSession`, `renderCheckoutMarkup`, `pollOrderStatus`) that talks only to the merchant backend and renders an accessible Solana Pay checkout snippet.

## Devnet Quickstart

Configure environment variables (devnet or localnet only; never commit real secrets):

```bash
export TSIX_API_BASE_URL="http://localhost:8080"
export TSIX_API_KEY="tsix_test_replace_me"
export TSIX_WEBHOOK_SECRET="whsec_replace_with_32_byte_base64_secret"
export MERCHANT_DESTINATION="11111111111111111111111111111111"
export MERCHANT_ASSET="4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU"
export MERCHANT_NETWORK="solana-devnet"
export PORT="3001"
```

Start the reference merchant server:

```bash
node examples/merchant-checkout/server.mjs
```

Create an idempotent 5.00 USDC (`5000000` base units) order:

```bash
curl -X POST http://127.0.0.1:3001/orders \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: order-demo-001" \
  -d '{
    "amount": "5000000",
    "asset": "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU",
    "network": "solana-devnet",
    "purpose": "Devnet Coffee"
  }'
```

Poll order status:

```bash
curl http://127.0.0.1:3001/orders/<order_id>
```

## Verification

Run the end-to-end test suite (spins up both the reference merchant server and a mock TSIX Payments API):

```bash
node --test examples/merchant-checkout/test/merchant-checkout.test.mjs
```
