# Payments Core schema releases

Apply migrations from the release binary with `payments-core migrate up`. Set `PAYMENTS_CORE_DATABASE_URL` for this command to the connection for the database role that owns the Payments Core schemas. Wait for the command to finish before starting the release.

Configure the service with its runtime database connection and `PAYMENTS_CORE_MIGRATION_MODE=external`. When the chain event inbox is configured, startup reads the migration version and requires a clean database at the minimum version supported by that binary. The runtime role needs read access to `public.payments_schema_migrations` and the permissions required by its queries. Schema ownership and runtime login belong to separate roles.

The default `auto` mode preserves automatic migration for a fresh local inbox. A clean schema at or above the minimum starts without invoking the migrator in either mode.

## Roll back the binary

Deploy the first rollback-compatible Payments Core binary before applying the ledger migration. Retain that binary as the rollback target. For an additive later release, roll back the service binary while keeping the newer schema and its data. Use external migration mode and the same runtime role. Check readiness and a signed inbox delivery before resuming traffic.

The older pre-bridge binary still invokes its embedded migrations on inbox startup and cannot serve as the rollback target once the schema is newer. A schema rollback is a separate operation. The ledger down migration removes accounting history.
