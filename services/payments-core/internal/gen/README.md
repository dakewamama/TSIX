# Generated code

oapi-codegen and sqlc generate this directory. Run `mise run gen` to update every client, or `mise run gen -- --sql-only` to regenerate Payments Core queries from the migration and query files.

See the [Payments Core schema runbook](../../../../docs/runbooks/payments-core-schema.md) for migration credentials, automatic and external startup modes, and binary rollback.

For the database integration test, set `PAYMENTS_MIGRATION_TEST_DATABASE_URL` to a fresh database named `payments_migration_test`.
