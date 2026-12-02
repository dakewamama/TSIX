# services/payments-core

Go service for TSIX Payments. Owner: Dake. Design: `docs/architecture/system-design.md` section 5.

## Stack

- Go 1.25, chi with oapi-codegen strict server, sqlc with pgx v5, River for jobs, golang-migrate.
- Module: `github.com/dakewamama/TSIX/services/payments-core`.
- Generated code lives in `internal/gen/` and is never edited by hand. Change `contracts/openapi/payments.v1.yaml` or `db/queries/*.sql`, then `mise run gen`.

## Rules

- Bounded contexts are packages under `internal/` (`merchants`, `intents`, `ledger`, `routing`, `ramps`, `subscriptions`, `settlement`, `recon`, `webhooks`, `compliance`). No package reaches into another's tables.
- Handlers only write state and enqueue River jobs in one transaction (`InsertTx`). External calls happen inside jobs with deterministic idempotency keys.
- Ledger entries are append-only. Corrections are new transactions. Every transaction balances per mint.
- Payment intent transitions use optimistic locking (`WHERE status = $from AND version = $v`).
- Persist a transaction signature before broadcasting it.
- An ambiguous provider result stays unresolved; never fail over until it is reconciled.
- Ledger, routing and subscriptions follow the M2 decisions (RS-02, RS-06, RS-07). Check the ADR before building.
- Use `log/slog` with structured fields. Never log API keys, webhook secrets or raw provider credentials.
- Errors wrap with `%w`; no `panic` in request paths.

## Tests

- `go test ./...` with table tests. Database tests run against the Compose Postgres (`payments` database).
- Ledger invariants get property tests.
