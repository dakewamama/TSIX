---
paths:
  - "**/migrations/**"
  - "**/db/**"
---

# Database migrations

- Each service owns its database: payments-core uses `payments`, agent-control uses `agents`. Never query another service's database.
- Create migrations with the `new-migration` skill. Never edit or delete a committed migration; the `guard-paths` hook blocks it.
- Every migration has an up and a down step. A down step that cannot restore data says so in a comment.
- Money columns are `BIGINT` or `NUMERIC(39,0)` plus a mint or asset column. Never `REAL`, `DOUBLE PRECISION` or `MONEY`.
- Append-only tables (ledger entries, audit events, outbox) revoke `UPDATE` and `DELETE` from the application role.
- Add indexes in the same migration as the query that needs them; use `CREATE INDEX CONCURRENTLY` in a separate migration for large tables.
- After schema changes run `mise run gen` so sqlc output stays in sync.
