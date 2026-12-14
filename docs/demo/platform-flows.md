# TSIX Platform Demo: Flows A, B and C

This guide documents the runnable platform demo for issue #96 (L-06), exercising TSIX Payments, cross-mint routing, and TSIX Agent Controls end to end from a clean checkout.

## Running the Demo

Run the standalone demo script with Node.js (no external services or credentials required):

```bash
node tools/scripts/demo-platform.mjs
```

Run the automated verification suite:

```bash
node --test tools/scripts/test/demo-platform.test.mjs
```

The test file is also included in `mise run test:scripts`.

## Architecture Verified

The demo starts two isolated local HTTP services on loopback ports with separate state stores, matching the production boundary in `docs/architecture/system-design.md`:

- **Payments Core** (`payments` database): merchant payment intents, provider routing, failover guards, signed chain-event ingestion, and double-entry ledger postings.
- **Agent Control** (`agents` database): Ed25519 request authentication with nonce replay protection, Swig-aligned budget policy checks, terms-bound approval handoffs, and idempotent execution receipts.

Neither service accesses the other's storage or private internals. They interoperate strictly through public HTTP contracts and canonical Solana payment references.

## Flows Demonstrated

### Flow A: Direct Merchant Stablecoin Payment

1. Merchant creates a payment intent via `POST /v1/payment_intents` using the canonical USDC devnet mint (`4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU`), integer base units (`1500000`), and an `Idempotency-Key`.
2. Replaying the same `Idempotency-Key` returns the original `intent_id` without creating a duplicate intent.
3. The routing engine selects the `direct` Solana rail (`tsix_payments` program `9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1`).
4. Standard-Webhook-signed `confirmed` and `finalized` chain events advance the intent from `requires_payment` to `processing` to `succeeded`.
5. Double-entry ledger batches (`payer_clearing` -> `merchant_pending` + `fees`, then `merchant_pending` -> `merchant_available`) sum to zero in integer base units.

### Flow B: Routed Cross-Mint Settlement

1. Merchant requests `2000000` base units of `USDC` settlement while the payer supplies a devnet `USDT` mirror mint.
2. The first routing attempt enters `unresolved` state to simulate an ambiguous broadcast.
3. Attempting failover while the prior attempt is `unresolved` is blocked fail-closed with HTTP `409` (`failover_blocked`), ensuring an ambiguous payment is never retried before reconciliation.
4. After explicit reconciliation marks the first attempt `failed`, the routing engine ranks candidate quotes, filters out insufficient output, and selects the winning `JupiterV2` quote where `out_amount >= required_amount`.
5. Signed `confirmed` and `finalized` chain events settle the intent to `succeeded` with balanced double-entry ledger batches.

### Flow C: AI Agent Pays TSIX Merchant with Approval Handoff

1. Merchant creates a payment intent for `3500000` base units of `USDC` on Payments Core.
2. The AI agent queries its remaining budget on Agent Control (`GET /v1/organizations/{org}/agents/{agent}/budget`) using Ed25519 request signing.
3. Refusal path: an over-budget execution (`15000000` > `10000000` hard limit) returns `outcome: "denied"`.
4. The agent submits the `3500000` payment, which exceeds the `1000000` auto-approve threshold. Agent Control returns `outcome: "requires_approval"` with a terms-bound `approval_id`, `terms_hash`, and single-use `magic_link_url`.
5. The owner opens the magic link and co-signs the exact canonical terms (`tsix-approval-terms-v1`) with an Ed25519 key via `POST /v1/approvals/{approval_id}/approve`.
6. The agent polls `GET /v1/approvals/{approval_id}`, confirms `status: "approved"`, and executes with the same `Idempotency-Key` and `approval_id`.
7. Replaying the same `Idempotency-Key` with a fresh nonce returns the identical receipt without re-signing (`signCount === 1`).
8. Signed `confirmed` and `finalized` chain events finalize the merchant payment intent on Payments Core to `succeeded` with the exact signature returned by Agent Control and zero-sum ledger entries.
