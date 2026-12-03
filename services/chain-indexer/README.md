# Chain indexer

The indexer accepts Helius raw JSON-parsed transaction batches at `POST /webhooks/helius`. In Helius, select Raw Devnet and monitor the capstone program address from the [devnet record](../../docs/capstone/devnet.md). Set Helius's `authHeader` to the value supplied through `CHAIN_INDEXER_WEBHOOK_AUTHORIZATION`.

| Setting | Default |
|---|---|
| `CHAIN_INDEXER_ADDR` | `0.0.0.0:8082` |
| `CHAIN_INDEXER_NETWORK` | `solana-localnet`. Set `solana-devnet` for Raw Devnet. |
| `CHAIN_INDEXER_WEBHOOK_AUTHORIZATION` | Unset. The webhook answers HTTP 503 until configured. |

`GET /healthz` reports process liveness. An authenticated webhook receives an array of decoded [chain events](../../contracts/events/capstone-chain-event.schema.json). With delivery configured, the indexer commits observations before acknowledging the webhook. Without a database URL, the endpoint runs in decode-only mode.

## Configure durable delivery

Set `CHAIN_INDEXER_DATABASE_URL` to the indexer's dedicated database. Compose creates `chain_indexer` for a fresh volume. To keep an existing Compose volume, create that database with its existing Postgres service before enabling delivery. The indexer applies its migrations at startup.

Set a distinct destination and signing secret for each consumer.

| Consumer | Destination | Signing secret |
|---|---|---|
| Payments Core | `CHAIN_INDEXER_PAYMENTS_CORE_URL` | `CHAIN_INDEXER_PAYMENTS_CORE_SECRET` |
| Agent Control | `CHAIN_INDEXER_AGENT_CONTROL_URL` | `CHAIN_INDEXER_AGENT_CONTROL_SECRET` |

Signing secrets use the Standard Webhooks `whsec_` prefix and at least 24 base64-encoded random bytes. The indexer permits HTTPS destinations, loopback HTTP and the matching Compose service hostname. It sends `webhook-id`, `webhook-timestamp` and `webhook-signature` over the exact [delivery body](../../contracts/events/chain-event-delivery.schema.json). Consumers acknowledge with a 2xx response and use `webhook-id` for idempotency. The indexer retries partial failures and sends confirmed before finalized to each consumer.

For Compose, use `http://payments-core:8080/internal/chain-events` for Payments Core and `http://agent-control:8081/internal/chain-events` for Agent Control. Set each consumer's `PAYMENTS_CORE_CHAIN_EVENT_SECRET` or `AGENT_CONTROL_CHAIN_EVENT_SECRET` to its matching indexer signing secret. The consumers return 204 after writing or matching the persisted bytes, 401 for invalid authentication, and 409 when an accepted ID is reused with different bytes.

On devnet the indexer confirms observations via Solana's public devnet RPC. On localnet, `CHAIN_INDEXER_RPC_URL` defaults to `http://127.0.0.1:8899` or the Compose validator, and accepts only loopback or the Compose validator hostname. Delivery starts once the database and both consumer configurations are present.

## Restart recovery

With durable delivery enabled, the indexer scans finalized signatures for the capstone program on startup and checks for new history every 20 seconds. The first scan walks the history available from the configured RPC. Subsequent scans stop at the last completed checkpoint. Each pass handles up to 10 signatures. A restart resumes at the saved page boundary. Recovered events use the same observation and delivery queue as webhooks, so an overlap produces one set of jobs per event.

The scan advances only after storing the page's decoded events. If an RPC error or an unavailable transaction interrupts a page, the indexer logs a retry and retains that page's starting position. If the RPC's history ends before the saved checkpoint, check RPC history coverage before resuming. A reset local validator should use a fresh localnet indexer database.

The [test fixtures](tests/fixtures/) preserve the relevant fields from the public devnet registration and smoke payment transactions returned by `getTransaction` with `jsonParsed` encoding. The Rust test compares the decoded records to the expected fixtures and the contracts suite validates them against the schema.

Run the PostgreSQL integration tests against a dedicated database using `CHAIN_INDEXER_TEST_DATABASE_URL` and `cargo test -p chain-indexer --locked -- --ignored`. They cover signed delivery to both consumers and backfill across a restart and an RPC interruption.
