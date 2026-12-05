# RS-07 ledger selection gate

- Issue [#39](https://github.com/dakewamama/TSIX/issues/39)
- Proposed decision [ADR 0014](../adr/0014-ledger-postgres-vs-formance.md)
- Formance Ledger v2.4.18, [source commit `83cd8dc7`](https://github.com/formancehq/ledger/tree/83cd8dc7a66ba02a0418a36ec45663b19e26dcb3), MIT
- Ledger v2 HTTP API and Node 22 built-ins, with no vendor SDK

## Reproduce

Use the [pinned Compose fixture](rs-07-formance.compose.yaml) and the [comparison test](rs-07-ledger.test.mjs). The fixture publishes only a loopback HTTP port and uses a disposable PostgreSQL instance. The test reads a sampled Solana devnet transaction from RPC at finalized commitment. It does not send a Solana transaction.

```sh
docker compose -p tsix-rs07-form -f docs/research/rs-07-formance.compose.yaml up -d --wait
node --test docs/research/rs-07-ledger.test.mjs
docker compose -p tsix-rs07-form -f docs/research/rs-07-formance.compose.yaml down --volumes
```

## Observations

The test matched the [deployed capstone program](../capstone/devnet.md), the signature and the recorded slot against the finalized RPC result. It compared the actual token balances for the payer and the merchant before posting to the ledger.

| Evidence | Result |
|---|---|
| Finalized transaction | [`4yHaTdmZ…LcF75`, slot 528706995](https://explorer.solana.com/tx/4yHaTdmZUUwFAWzr4tubVdJFahHTYeCPCy2kaXSPvpDUmJ676XekmpTRnYmTJ7VLMWhMMbRkA8NneZDJCxoLcF75?cluster=devnet) |
| Program | `8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN` |
| Mint | `7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3` |
| Devnet token balances | Source 100,000,000 to 99,000,000. Merchant 0 to 1,000,000. |
| Staged confirmation | 1,000,000 in merchant pending. No available account yet. |
| Posted finality | Merchant pending 0, available 1,000,000, payer clearing 0, external source -1,000,000. |
| Repeated delivery | The same idempotency key returned the existing postings. Another key with the same confirmation reference returned 409. Two transaction records remained. |
| Application rollback after finality POST | The local test row count dropped from one to zero. The test read and verified the committed Formance posting before a retry returned its existing transaction ID. |

The confirmation stage was reconstructed from the finalized sample to exercise the ledger lifecycle. The vendor asset code `TESTUSD/6` is a fixture alias. Each ledger posting carries the network and mint in metadata. No production asset naming scheme or SDK implementation was evaluated.

## Implication for Payments Core

Formance preserved the observed token amounts and safely deduplicated these postings. Its HTTP API commits independently from Payments Core. Adopting it would require a durable pending state, an outbox consumer with deterministic keys, and reconciliation between the two stores before a payment can expose its final ledger state.

The proposed MVP choice keeps the ledger in Payments Core's PostgreSQL transaction with the payment state and job enqueue. #50 still needs to implement and test append-only entries, balance constraints per mint, pending-to-available transitions and reversals. The spike did not compare throughput or evaluate the Formance connector, reconciliation or cloud offerings.
