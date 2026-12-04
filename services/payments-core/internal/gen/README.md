# Generated code

oapi-codegen and sqlc generate this directory. Run `mise run gen` to update every client, or `mise run gen -- --sql-only` to regenerate Payments Core queries from the migration and query files.

Run `payments-core migrate up` with `PAYMENTS_CORE_DATABASE_URL` set to the target database. Payments Core also applies pending migrations before serving the chain event inbox when it is enabled. For the database integration test, set `PAYMENTS_MIGRATION_TEST_DATABASE_URL` to a fresh database named `payments_migration_test`.
