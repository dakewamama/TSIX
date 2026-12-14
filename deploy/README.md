# Deployment

TSIX runs three backend services on Fly.io against Solana devnet (never mainnet) and Fly Managed Postgres with separate `payments`, `agents`, and `indexer` databases.

Live deploys are human-only operations (see `AGENTS.md`).

## Services

| Service | Fly App | Internal Port | Health Checks | Dockerfile | Fly Config | Migrations |
|---|---|---|---|---|---|---|
| `payments-core` | `tsix-payments-core` | `8080` | `GET /readyz` (readiness), `GET /healthz` (liveness) | `deploy/docker/payments-core.Dockerfile` | `deploy/fly/fly.payments-core.toml` | Fly `release_command` (`/payments-core migrate up`) with `PAYMENTS_CORE_MIGRATION_MODE=external` |
| `agent-control` | `tsix-agent-control` | `8081` | `GET /healthz` | `deploy/docker/agent-control.Dockerfile` | `deploy/fly/fly.agent-control.toml` | Automatic SQLx migrations on startup from `/migrations` |
| `chain-indexer` | `tsix-chain-indexer` | `8082` | `GET /healthz` | `deploy/docker/chain-indexer.Dockerfile` | `deploy/fly/fly.chain-indexer.toml` | Automatic SQLx migrations on startup from `/migrations` |

All production images are multi-stage builds targeting distroless Debian 12 runtimes with non-root `USER nonroot:nonroot`.

## Required Fly Secrets

Never commit secrets to this repository. Set every required secret per app with `fly secrets set --app <app> KEY=VALUE` before the first deploy.

### `tsix-payments-core`

- `PAYMENTS_CORE_DATABASE_URL`: PostgreSQL connection string for the `payments` database.
- `PAYMENTS_CORE_CHAIN_EVENT_SECRET`: Shared HMAC secret (`whsec_<base64>`, at least 24 decoded bytes) matching `CHAIN_INDEXER_PAYMENTS_CORE_SECRET` for `POST /internal/chain-events`.
- `PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY`: Base64-encoded 32-byte key used to encrypt merchant webhook signing secrets at rest.

Optional non-secret environment overrides:
- `OTEL_EXPORTER_OTLP_ENDPOINT`: OTLP HTTP collector endpoint if tracing is enabled.

### `tsix-agent-control`

- `AGENT_CONTROL_DATABASE_URL`: PostgreSQL connection string for the `agents` database.
- `AGENT_CONTROL_REGISTRY_TOKEN`: Bearer token required for organization and agent registration endpoints.
- `AGENT_CONTROL_CHAIN_EVENT_SECRET`: Shared HMAC secret (`whsec_<base64>`, at least 24 decoded bytes) matching `CHAIN_INDEXER_AGENT_CONTROL_SECRET` for `POST /internal/chain-events`.

Optional non-secret environment overrides:
- `AGENT_CONTROL_SWIG_BINDINGS`: Swig wallet binding configuration for devnet agent policy mirrors.

### `tsix-chain-indexer`

- `CHAIN_INDEXER_DATABASE_URL`: PostgreSQL connection string for the `indexer` database.
- `CHAIN_INDEXER_WEBHOOK_AUTHORIZATION`: Exact `Authorization` header value expected from Helius devnet webhooks on `POST /webhooks/helius`.
- `CHAIN_INDEXER_PAYMENTS_CORE_SECRET`: Shared HMAC secret (`whsec_<base64>`, at least 24 decoded bytes) matching `PAYMENTS_CORE_CHAIN_EVENT_SECRET`. Must be distinct from `CHAIN_INDEXER_AGENT_CONTROL_SECRET`.
- `CHAIN_INDEXER_AGENT_CONTROL_SECRET`: Shared HMAC secret (`whsec_<base64>`, at least 24 decoded bytes) matching `AGENT_CONTROL_CHAIN_EVENT_SECRET`. Must be distinct from `CHAIN_INDEXER_PAYMENTS_CORE_SECRET`.

## Deploy (Human Only)

Run from the repository root:

```sh
fly deploy --config deploy/fly/fly.payments-core.toml .
fly deploy --config deploy/fly/fly.agent-control.toml .
fly deploy --config deploy/fly/fly.chain-indexer.toml .
```

## Smoke Checks

After deploying, verify health endpoints return HTTP 200:

```sh
curl -fsS https://tsix-payments-core.fly.dev/healthz
curl -fsS https://tsix-payments-core.fly.dev/readyz
curl -fsS https://tsix-agent-control.fly.dev/healthz
curl -fsS https://tsix-chain-indexer.fly.dev/healthz
```

## Validation

Run the automated deployment config test suite locally:

```sh
node --test tools/scripts/test/fly-deploy.test.mjs
```
