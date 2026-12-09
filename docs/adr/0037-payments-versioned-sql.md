# 0037. Version Payments Core migrations and queries

- Status: Proposed
- Date: 2026-12-04
- Issue: #46 (PC-02)
- Deciders: Alex
- Supersedes: none

## Context

ADR 0011 selects golang-migrate and sqlc. Payments Core previously applied the first inbox schema directly at startup. Existing deployments may already have that schema and stored deliveries.

## Decision

Embed the original paired migration in the Payments Core binary and run it with golang-migrate v4.19.1 and the pgx v5 driver. The original migration already tolerates an existing inbox. The runner records versions in `public.payments_schema_migrations`. Operators can run `payments-core migrate up`. In `auto` migration mode, enabling the webhook inbox applies pending migrations before serving only when the schema is below the binary's minimum runtime version. A clean schema at or above that version starts without running the migrator, so later migrations need `payments-core migrate up` ([schema release runbook](../runbooks/payments-core-schema.md)).

Pin sqlc v1.30.0 for the repository's Go 1.25.4 toolchain. Generate typed pgx queries from the same migration files and the inbox SQL under `db/queries`. Run an independent SQL drift check in the Go CI job.

## Alternatives considered

| Option | Why it was set aside |
| --- | --- |
| Keep applying embedded DDL directly | Startup would have no schema version or dirty migration state. |
| Keep inbox queries inline in HTTP handlers | CI could not check the query types against the migration schema. |

## Consequences

Existing rows survive adoption of the versioned runner. The first down migration drops the inbox and its stored deliveries. Replicas must run migrations through the versioned runner after upgrade.
