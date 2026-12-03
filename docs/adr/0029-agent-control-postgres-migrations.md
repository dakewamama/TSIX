# 0029. PostgreSQL migrations for Agent Control

- Status: Proposed
- Date: 2026-12-03
- Issue: #71 (AC-01)
- Deciders: Dake, Alex, Jeremy
- Supersedes: none

## Context

ADR 0012 selects Axum, SQLx and Utoipa for Agent Control. SQLx's umbrella crate resolves the optional MySQL driver and its RSA dependency into the workspace lockfile even for a PostgreSQL-only build. The service has its own `agents` database under ADR 0006.

## Decision

Use SQLx Core and its PostgreSQL driver. Run versioned migrations before binding HTTP so a migration failure stops startup. SQLx tracks applied versions and coordinates concurrent PostgreSQL migrators. Put Agent Control tables in the `agent_control` schema, whose first migration establishes the namespace.

Compose supplies `AGENT_CONTROL_DATABASE_URL`. The service looks for migrations in `services/agent-control/migrations` when started from the repository root. The container bundles the same SQL and sets `AGENT_CONTROL_MIGRATIONS_DIR` to its location. The database connection uses Rustls when TLS is configured.

## Alternatives considered

| Option | Tradeoff |
|---|---|
| SQLx umbrella crate with embedded migration macros | Embeds SQL in the binary and adds optional database drivers to the lockfile. |
| External migration command | Requires development and deployment callers to coordinate a separate startup step. |

## Consequences

- Service images must ship their matching migrations. CI and local builds use the checked-in lockfile for reproducibility.
- `/healthz` remains a process liveness check after startup. Utoipa serves `/openapi.yaml`, and the HTTP test compares it against the contract in Git.
- AC-02 adds organization and agent tables through new migrations.
