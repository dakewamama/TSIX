# Chain indexer

The indexer accepts Helius raw JSON-parsed transaction batches at `POST /webhooks/helius`. In Helius, select Raw Devnet and monitor the capstone program address from the [devnet record](../../docs/capstone/devnet.md). Set Helius's `authHeader` to the value supplied through `CHAIN_INDEXER_WEBHOOK_AUTHORIZATION`.

| Setting | Default |
|---|---|
| `CHAIN_INDEXER_ADDR` | `0.0.0.0:8082` |
| `CHAIN_INDEXER_NETWORK` | `solana-localnet`. Set `solana-devnet` for Raw Devnet. |
| `CHAIN_INDEXER_WEBHOOK_AUTHORIZATION` | Unset. The webhook answers HTTP 503 until configured. |

`GET /healthz` reports process liveness. An authenticated webhook receives an array of decoded [chain events](../../contracts/events/capstone-chain-event.schema.json). IX-01 has no storage or outbound delivery. Consumer registration, signing and retries are tracked in [IX-02](https://github.com/dakewamama/TSIX/issues/69).

The [test fixtures](tests/fixtures/) preserve the relevant fields from the public devnet registration and smoke payment transactions returned by `getTransaction` with `jsonParsed` encoding. The Rust test compares the decoded records to the expected fixtures and the contracts suite validates them against the schema.
