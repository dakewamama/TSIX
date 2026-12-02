# Event and record schemas

JSON Schemas (draft 2020-12) for the records the two products exchange and for indexer and webhook payloads. They implement the shared service contracts in `docs/architecture/system-design.md` section 0.4.

| Schema | Record | Status |
|---|---|---|
| `execution-receipt.schema.json` | Execution receipt | Stub |
| `payment-intent.schema.json` | Payment intent | Planned (F-11) |
| `provider-quote.schema.json` | Provider quote | Planned (F-11) |
| `authorization-decision.schema.json` | Authorization decision | Planned (F-11) |
| `financial-commitment.schema.json` | Financial commitment | Planned (F-11) |
| `reconciliation-record.schema.json` | Reconciliation record | Planned (F-11) |

Every event envelope carries `type`, `version`, `id`, `occurred_at` and `data`. Amounts are decimal digit strings next to an asset and network.
