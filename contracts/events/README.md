# Event and record schemas

JSON Schemas (draft 2020-12) for the records the two products exchange and for indexer and webhook payloads. They implement the shared service contracts in `docs/architecture/system-design.md` section 0.4.

| Schema | Record | Example | Rules beyond required fields |
|---|---|---|---|
| `payment-intent.schema.json` | Payment intent | [example](examples/payment-intent.json) | New revision on material change; `payment_mode` immediate or metered session |
| `provider-quote.schema.json` | Provider quote | [example](examples/provider-quote.json) | Bound to one intent revision; not a settlement record |
| `authorization-decision.schema.json` | Authorization decision | [example](examples/authorization-decision.json) | `approved` and `pending_approval` need `expires_at`; a rejection is distinct from pending |
| `financial-commitment.schema.json` | Financial commitment | [example](examples/financial-commitment.json) | `closed` needs closure evidence and zero unresolved; `open` has none |
| `execution-receipt.schema.json` | Execution receipt | [example](examples/execution-receipt.json) | On-chain rails need a signature; `confirmed`/`finalized` need verification and `settled_at`; `unresolved` is not `failed` |
| `reconciliation-record.schema.json` | Reconciliation record | [example](examples/reconciliation-record.json) | `matched` needs receipt and ledger event; a `correction` points at the record it corrects |

`common.schema.json` holds the shared definitions: the envelope (`type`, `version`, `id`, `occurred_at`, `data`), IDs, timestamps, and money. Amounts are decimal digit strings that fit a `u64`, always next to an `asset` (mint address, never a symbol) and a `network` (devnet or localnet until mainnet readiness, X-07).

`tools/scripts/test/contracts.test.mjs` compiles every schema, validates each example, and checks that the forbidden shapes (float or numeric amounts, currency symbols, mainnet, missing evidence) are rejected. Run it with `mise run test:scripts`. Change a schema and its example in the same PR.

## Capstone chain events

`capstone-chain-event.schema.json` describes the indexer's decoded observations of `AgentRegistered` and `PaymentExecuted`. The records identify the transaction and source position, and pair each payment amount with its mint and network. See the [devnet webhook fixtures](../../services/chain-indexer/tests/fixtures/) for both variants.
