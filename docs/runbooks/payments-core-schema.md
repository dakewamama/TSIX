# Payments Core schema releases

Apply migrations from the release binary with `payments-core migrate up`. Set `PAYMENTS_CORE_DATABASE_URL` for this command to the connection for the database role that owns the Payments Core schemas. Wait for the command to finish before starting the release.

Configure the service with its runtime database connection and `PAYMENTS_CORE_MIGRATION_MODE=external`. When the chain event inbox is configured, startup reads the migration version and requires a clean database at the minimum version supported by that binary. The runtime role needs read access to `public.payments_schema_migrations` and the permissions required by its queries. Schema ownership and runtime login belong to separate roles.

The default `auto` mode preserves automatic migration for a fresh local inbox. A clean schema at or above the minimum starts without invoking the migrator in either mode.

## Roll back the binary

Deploy the first rollback-compatible Payments Core binary before applying the ledger migration. Retain that binary as the rollback target. For an additive later release, roll back the service binary while keeping the newer schema and its data. Use external migration mode and the same runtime role. Check readiness and a signed inbox delivery before resuming traffic.

The older pre-bridge binary still invokes its embedded migrations on inbox startup and cannot serve as the rollback target once the schema is newer. A schema rollback is a separate operation. The ledger down migration removes accounting history.

## Provision ledger access

After migration 5, grant the runtime role the privileges used to post and replay ledger batches. Run these grants as the migration owner, replacing `payments_core_runtime` with the deployed runtime role.

```sql
GRANT USAGE ON SCHEMA payments_ledger TO payments_core_runtime;
GRANT SELECT, INSERT ON payments_ledger.transactions, payments_ledger.entries TO payments_core_runtime;
GRANT UPDATE (sealed) ON payments_ledger.transactions TO payments_core_runtime;
GRANT USAGE ON SEQUENCE payments_ledger.transactions_id_seq TO payments_core_runtime;
```

Keep the runtime role outside the migration owner's role memberships. The seal update is limited to the `sealed` column and the trigger permits only the initial seal. Runtime tests exercise posting, replay, and refusal of data mutations and trigger changes.

## Provision job and outbox access

Migrations 6 and 7 apply River's schema (River v0.44.1 migration line `main`, versions 1 to 7) in the default schema and record those versions in `river_migration`, so `rivermigrate` finds nothing pending. Migration 8 adds `payments_outbox`. Grant the runtime role access after migration 8:

```sql
GRANT SELECT, INSERT, UPDATE, DELETE ON river_job, river_leader, river_queue, river_notification TO payments_core_runtime;
GRANT SELECT ON river_migration TO payments_core_runtime;
GRANT USAGE ON SEQUENCE river_job_id_seq, river_notification_id_seq TO payments_core_runtime;
GRANT USAGE ON SCHEMA payments_outbox TO payments_core_runtime;
GRANT SELECT, INSERT, UPDATE ON payments_outbox.streams, payments_outbox.cursors TO payments_core_runtime;
GRANT SELECT, INSERT ON payments_outbox.events TO payments_core_runtime;
GRANT USAGE ON SEQUENCE payments_outbox.events_id_seq TO payments_core_runtime;
```

Outbox events are append-only. Rolling back migration 6 removes every River job, and rolling back migration 8 removes unpublished events.

## Provision payment intents

Apply migration 9 before enabling payment intents. Intent creation also writes the outbox and River tables, so apply the job and outbox grants above first. Run these grants as the migration owner.

```sql
GRANT USAGE ON SCHEMA payments_intents TO payments_core_runtime;
GRANT SELECT, INSERT ON payments_intents.intents TO payments_core_runtime;
```

These grants cover only what this release runs: intent creation and reads. The confirmation, finality and expiry queries in the store update intents, but no runtime path calls them yet. Grant `UPDATE ON payments_intents.intents` in the release that wires those transitions to the runtime (the rail work after #149), not before, so the runtime role keeps least privilege until it needs to change intent state.

A settlement signature can confirm at most one intent. Migration 9 enforces this with the partial unique index `intents_settlement_signature`.

Creation stores the intent, its `payment_intent.created` outbox event and the relay job in the idempotency transaction. Each merchant, key mode and idempotency key creates at most one intent. A key reused after its 24 hour replay window returns HTTP 422 `idempotency_key_reused`.

Both intent endpoints return HTTP 501 when the intent, outbox or River tables are absent. From the merchant webhooks release, intent creation also writes the outbox tenant columns of migration 10, so it returns HTTP 501 until migration 10 is applied; intent reads keep working at migration 9. The remaining API routes can start against a compatible earlier schema, so the startup minimum stays at migration 4.

## Provision merchant webhooks

Migration 10 adds `payments_webhooks.endpoints` and `payments_webhooks.deliveries`, tenant columns on `payments_outbox.events`, and the `webhooks:read` and `webhooks:write` API key scopes. Apply it and these grants, as the migration owner, before starting a release that runs the job worker. The job, outbox and intent grants above are also required.

```sql
GRANT USAGE ON SCHEMA payments_webhooks TO payments_core_runtime;
GRANT SELECT, INSERT ON payments_webhooks.endpoints TO payments_core_runtime;
GRANT UPDATE (disabled_at) ON payments_webhooks.endpoints TO payments_core_runtime;
GRANT SELECT, INSERT ON payments_webhooks.deliveries TO payments_core_runtime;
GRANT UPDATE (status, attempts, last_attempt_at, last_response_status, last_error, completed_at)
    ON payments_webhooks.deliveries TO payments_core_runtime;
GRANT USAGE ON SEQUENCE payments_webhooks.deliveries_delivery_id_seq TO payments_core_runtime;
```

The worker uses the River grants above: it updates and deletes `river_job` rows, elects a leader in `river_leader` and reads `river_queue`. Disabling an endpoint is the only endpoint update, so the runtime role gets `UPDATE` on `disabled_at` alone.

Set `PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY` to 32 random bytes in base64. Endpoint signing secrets are stored only as AES-256-GCM ciphertext under this key, bound to the endpoint ID. Losing the key makes every stored secret unreadable, so keep it in the secret store with the database credentials. Without the key the webhook routes return HTTP 501. Key rotation is not supported yet.

The job worker starts when the database is reachable at startup and its schema is clean at migration 10 or later. It runs the outbox relay, the webhook deliveries and a sweeper once a minute. On an older schema the service logs a warning, keeps the client insert-only, and jobs wait in `river_job`; restart after migrating. The API startup minimum stays at migration 4 because every route already answers 501 when its tables or columns are absent, so an older schema keeps serving intent reads and the inbox during a staged rollout. Intent creation is not among them: it needs migration 10 and answers 501 before it, so apply migration 10 before deploying this release where merchants create intents. The worker has its own minimum instead (`migrations.WorkerVersion`).

Deliveries retry for about 72 hours over 15 attempts. A delivery that uses every attempt is marked `failed` and the endpoint's next event for the same object proceeds. The sweeper logs at error level `re-armed outbox relays that River discarded` and `recovered webhook deliveries without a live job`; alert on both. Merchants see failed deliveries with `GET /v1/webhook_endpoints/{endpoint_id}/deliveries` and resend one with `POST /v1/webhook_deliveries/{delivery_id}/replay`.

Rolling back migration 10 deletes every endpoint, secret and delivery record, removes the webhook scopes from API keys and deletes keys left without a scope.
