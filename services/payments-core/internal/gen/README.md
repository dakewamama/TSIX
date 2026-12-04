# Generated code

oapi-codegen and sqlc generate this directory. Run `mise run gen` to update every client, or `mise run gen -- --sql-only` to regenerate Payments Core queries from the migration and query files.

Run `payments-core migrate up` with `PAYMENTS_CORE_DATABASE_URL` set to the target database. The database role needs permission to create the version table in `public` and apply the inbox migrations. Payments Core also applies pending migrations before serving the chain event inbox when it is enabled. Connection, PostgreSQL statement, and migration lock timeouts apply separately for each migration operation.

For the database integration test, set `PAYMENTS_MIGRATION_TEST_DATABASE_URL` to a fresh database named `payments_migration_test`.
