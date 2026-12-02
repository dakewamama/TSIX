---
name: new-migration
description: Add a database migration to payments-core (golang-migrate) or agent-control (sqlx). Use whenever a table, column, index or constraint changes.
---

# New migration

1. Pick the service. Each owns its database; never cross databases.
   - payments-core: `services/payments-core/db/migrations/`, golang-migrate pair `NNNNNN_<slug>.up.sql` and `NNNNNN_<slug>.down.sql`.
   - agent-control: `services/agent-control/migrations/`, sqlx reversible pair `<timestamp>_<slug>.up.sql` and `.down.sql`.
2. Number: next sequence after the highest existing file (payments-core), or a UTC timestamp `YYYYMMDDHHMMSS` (agent-control).
3. Never modify a committed migration. Fix mistakes with a new migration.
4. Follow `.claude/rules/migrations.md`: integer money columns plus a mint or asset column, append-only tables revoke UPDATE and DELETE, explicit down steps.
5. Update queries (`services/payments-core/db/queries/*.sql` or sqlx queries) and run `mise run gen`.
6. Run the migration up, down and up again against the Compose database (`mise run dev`, then the service's migrate task) and run the service tests.
