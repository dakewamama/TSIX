# Secrets Management and Key Rotation

Operational runbook for provisioning, protecting, and rotating secrets across TSIX services on Fly.io and local devnet tooling.

Live Fly.io secret updates and devnet key operations are human-only actions (see `AGENTS.md`). All TSIX deployments target Solana devnet or localnet, never mainnet.

## Secret Inventory

### `payments-core` (Fly app: `tsix-payments-core`)

| Secret | Format / Source | Purpose |
|---|---|---|
| `PAYMENTS_CORE_DATABASE_URL` | Fly Managed Postgres URI (`payments` DB) | Primary ledger, payment intents, and webhook storage |
| `PAYMENTS_CORE_CHAIN_EVENT_SECRET` | `whsec_<base64>` (min 24 decoded bytes) | Shared Standard Webhooks HMAC key for `POST /internal/chain-events`; must match `CHAIN_INDEXER_PAYMENTS_CORE_SECRET` |
| `PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY` | Base64-encoded 32-byte symmetric key | Encrypts merchant webhook signing secrets (`secret_ciphertext`) at rest |
| Merchant API keys | Issued via `payments-core key issue` (256-bit random secret) | Merchant auth for `/v1/payment-intents` (`intents:read`, `intents:write`). Only SHA-256 digests are stored in Postgres (ADR 0039) |
| Merchant webhook signing secrets | `whsec_<base64>` per endpoint | Signs outbound Standard Webhooks deliveries; stored encrypted with `PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY` |

### `agent-control` (Fly app: `tsix-agent-control`)

| Secret | Format / Source | Purpose |
|---|---|---|
| `AGENT_CONTROL_DATABASE_URL` | Fly Managed Postgres URI (`agents` DB) | Agent registry, policy mirror cache, and hash-chained audit log |
| `AGENT_CONTROL_REGISTRY_TOKEN` | High-entropy random bearer token (min 32 bytes) | Operator auth for `PUT /v1/organizations/{org}` and `PUT /v1/organizations/{org}/agents/{agent}` |
| `AGENT_CONTROL_CHAIN_EVENT_SECRET` | `whsec_<base64>` (min 24 decoded bytes) | Shared Standard Webhooks HMAC key for `POST /internal/chain-events`; must match `CHAIN_INDEXER_AGENT_CONTROL_SECRET` |
| Turnkey P-256 API keys | ECDSA P-256 API keypair per non-root agent user | Non-custodial signing via Turnkey MPC sub-organization (ADR 0010). Root quorum is never used for runtime signing |
| Agent Ed25519 request keys | Public key registered in Agent Control; private key held by caller | Authenticates signed agent requests (`GET .../budget`, `POST .../inspections`) |

### `chain-indexer` (Fly app: `tsix-chain-indexer`)

| Secret | Format / Source | Purpose |
|---|---|---|
| `CHAIN_INDEXER_DATABASE_URL` | Fly Managed Postgres URI (`indexer` DB) | Cursor, finality tracking, and delivery queue |
| `CHAIN_INDEXER_WEBHOOK_AUTHORIZATION` | Exact opaque `Authorization` header string | Authenticates inbound Helius devnet webhooks on `POST /webhooks/helius` |
| `CHAIN_INDEXER_PAYMENTS_CORE_SECRET` | `whsec_<base64>` (min 24 decoded bytes) | Signs chain-event deliveries to `payments-core`; must match `PAYMENTS_CORE_CHAIN_EVENT_SECRET` and differ from `CHAIN_INDEXER_AGENT_CONTROL_SECRET` |
| `CHAIN_INDEXER_AGENT_CONTROL_SECRET` | `whsec_<base64>` (min 24 decoded bytes) | Signs chain-event deliveries to `agent-control`; must match `AGENT_CONTROL_CHAIN_EVENT_SECRET` and differ from `CHAIN_INDEXER_PAYMENTS_CORE_SECRET` |

### `mcp-server` (`apps/mcp-server`)

| Secret | Format / Source | Purpose |
|---|---|---|
| `TSIX_AGENT_REQUEST_KEY_FILE` | Path to single-line base64 PKCS#8 Ed25519 key file | Preferred credential source for signing Agent Control requests (ADR 0048). Never set together with `TSIX_AGENT_REQUEST_KEY` |
| `TSIX_AGENT_REQUEST_KEY` | Inline base64 PKCS#8 Ed25519 key | Throwaway dev/test fallback only; avoid in desktop client configs |
| `TSIX_PAYMENTS_READ_TOKEN` | Merchant API key with `intents:read` scope | Read-only access to `payments-core` payment intents |
| OAuth JWKS / Issuer config | `TSIX_MCP_RESOURCE_URL`, `TSIX_MCP_OAUTH_ISSUER`, `TSIX_MCP_OAUTH_JWKS_URL` | Public resource-server validation for Streamable HTTP mode (ADR 0044); no shared OAuth client secret is stored in `mcp-server` |

## Fly.io Secret Provisioning

Generate random 32-byte secrets locally without printing them into shell history or logs:

```sh
# 32-byte base64 key (for PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY or whsec_<base64> payload)
openssl rand -base64 32
```

Provision required secrets per Fly app before the first deploy. Use `--stage` when batching multiple secret updates so machines restart once:

```sh
fly secrets set --stage --app tsix-payments-core \
  PAYMENTS_CORE_DATABASE_URL="<payments-db-uri>" \
  PAYMENTS_CORE_CHAIN_EVENT_SECRET="whsec_<base64-payments>" \
  PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY="<base64-32-bytes>"

fly secrets set --stage --app tsix-agent-control \
  AGENT_CONTROL_DATABASE_URL="<agents-db-uri>" \
  AGENT_CONTROL_REGISTRY_TOKEN="<random-operator-token>" \
  AGENT_CONTROL_CHAIN_EVENT_SECRET="whsec_<base64-agents>"

fly secrets set --stage --app tsix-chain-indexer \
  CHAIN_INDEXER_DATABASE_URL="<indexer-db-uri>" \
  CHAIN_INDEXER_WEBHOOK_AUTHORIZATION="<helius-auth-header>" \
  CHAIN_INDEXER_PAYMENTS_CORE_SECRET="whsec_<base64-payments>" \
  CHAIN_INDEXER_AGENT_CONTROL_SECRET="whsec_<base64-agents>"
```

Apply staged secrets and verify digests (values are never shown by Fly):

```sh
fly secrets deploy --app tsix-payments-core
fly secrets deploy --app tsix-agent-control
fly secrets deploy --app tsix-chain-indexer

fly secrets list --app tsix-payments-core
fly secrets list --app tsix-agent-control
fly secrets list --app tsix-chain-indexer
```

After every secret deploy, confirm health endpoints return HTTP 200:

```sh
curl -fsS https://tsix-payments-core.fly.dev/healthz
curl -fsS https://tsix-payments-core.fly.dev/readyz
curl -fsS https://tsix-agent-control.fly.dev/healthz
curl -fsS https://tsix-chain-indexer.fly.dev/healthz
```

## Zero-Downtime Key Rotation Procedures

### 1. Turnkey P-256 API Keys

Turnkey uses one sub-organization per customer organization and one non-root user per agent (ADR 0010).

1. Generate a new ECDSA P-256 API keypair in the operator vault (never on a shared machine or inside the repo).
2. Add the new P-256 public key to the target non-root agent user in the customer Turnkey sub-organization while keeping the previous API key active.
3. Update the runtime secret in the target Fly app (`fly secrets set --app tsix-agent-control ...`) and wait for the rolling restart to pass `/healthz`.
4. Run a devnet smoke check confirming signing succeeds with the new API key ID.
5. Delete the old P-256 API key from the Turnkey agent user and destroy the old private key material.

### 2. Ed25519 Agent Request Keys

1. Generate a new Ed25519 PKCS#8 private key outside the repository (or under gitignored `.keys/devnet/`) with owner-only permissions (`chmod 600` on Linux/macOS, user-profile ACL on Windows).
2. Extract the new base64 public key and register it for the agent in `agent-control` (or provision a replacement agent record if immutable per ADR 0032/0048) using `AGENT_CONTROL_REGISTRY_TOKEN`.
3. Update `TSIX_AGENT_REQUEST_KEY_FILE` in the MCP server or SDK runner to point to the new key file and restart the client.
4. Verify a signed call to `GET /v1/organizations/{organization_id}/agents/{agent_id}/budget` returns HTTP 200.
5. Securely delete the retired key file from disk and run `mise run audit:verify -- <organization_id>`.

### 3. Standard Webhooks Signing Secrets

#### Internal chain-event secrets (`CHAIN_INDEXER_*_SECRET` and `*_CHAIN_EVENT_SECRET`)

`chain-indexer` and its two consumers (`payments-core`, `agent-control`) share distinct `whsec_<base64>` secrets. Coordinate rotation per consumer pair:

1. Generate a fresh 32-byte secret formatted as `whsec_<base64>`.
2. Pause outbound delivery or stage the consumer update first:
   - Stage the new `PAYMENTS_CORE_CHAIN_EVENT_SECRET` on `tsix-payments-core` and matching `CHAIN_INDEXER_PAYMENTS_CORE_SECRET` on `tsix-chain-indexer`.
   - Deploy `tsix-payments-core` and `tsix-chain-indexer` together; any in-flight delivery rejected with HTTP 401 during the brief cutover window is automatically retried by the indexer queue without data loss.
3. Verify `POST /internal/chain-events` accepts deliveries with HTTP 200 and no auth errors appear in `fly logs`.
4. Repeat independently for the `agent-control` pair (`AGENT_CONTROL_CHAIN_EVENT_SECRET` and `CHAIN_INDEXER_AGENT_CONTROL_SECRET`), keeping the two secrets distinct.

#### Merchant webhook signing secrets and `PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY`

1. To rotate a merchant endpoint's `whsec_<base64>` signing secret, issue a replacement secret on the merchant endpoint, allow the merchant receiver to accept both old and new signatures during the overlap window, switch signing to the new secret, and remove the old secret once in-flight retries drain.
2. To rotate `PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY`, re-encrypt stored `payments_webhooks.endpoints.secret_ciphertext` rows in a maintenance transaction before cutting over the Fly secret, then verify outbound deliveries sign cleanly.

### 4. Merchant API Keys

Merchant API keys support overlap without downtime (ADR 0039):

1. Issue a replacement key with the same mode and scopes:

```sh
fly ssh console --app tsix-payments-core -C "/payments-core key issue <merchant-id> test intents:read intents:write"
```

2. Deliver the raw key once over an encrypted channel and update the caller (for `mcp-server`, update `TSIX_PAYMENTS_READ_TOKEN`).
3. Confirm requests authenticate with the new key ID and no 401 spikes occur.
4. Revoke the superseded key ID:

```sh
fly ssh console --app tsix-payments-core -C "/payments-core key revoke <merchant-id> <old-key-id>"
```

5. Confirm subsequent requests using the revoked key return HTTP 401.

### 5. PostgreSQL Connection URLs

Each service owns an isolated database (`payments`, `agents`, `indexer`). Rotate one database at a time:

1. Create a new Postgres role (for example `payments_v2`) with identical schema privileges to the current role and a freshly generated password.
2. Update the service's database URL secret on Fly:

```sh
fly secrets set --app tsix-payments-core PAYMENTS_CORE_DATABASE_URL="<new-payments-db-uri>"
```

3. Wait for the Fly rolling restart to complete and confirm `/readyz` and `/healthz` return HTTP 200.
4. Verify `pg_stat_activity` shows zero active connections from the old role.
5. Revoke login and drop the old Postgres role.
6. Repeat for `AGENT_CONTROL_DATABASE_URL` (`tsix-agent-control`) and `CHAIN_INDEXER_DATABASE_URL` (`tsix-chain-indexer`).

## Secret-Hygiene Rules

1. Never commit `.env*`, keypair files, `id.json`, `~/.config/solana/**`, or anything under `.keys/`.
2. Never place secrets in `deploy/fly/fly.*.toml` `[env]` blocks or `deploy/docker/*.Dockerfile` `ENV` instructions. All secrets enter Fly via `fly secrets set`.
3. Never log secrets, bearer tokens, private keys, raw API keys, or PII in application logs, audit evidence, or issue comments.
4. Keep `CHAIN_INDEXER_PAYMENTS_CORE_SECRET` and `CHAIN_INDEXER_AGENT_CONTROL_SECRET` strictly distinct so a compromise in one product cannot forge chain events to the other.
5. Prefer `TSIX_AGENT_REQUEST_KEY_FILE` over inline `TSIX_AGENT_REQUEST_KEY` so client config files (`claude_desktop_config.json`, `~/.claude.json`) contain only a file path. Restrict key file permissions to the local user (`chmod 600` on Unix).
6. Keep devnet and localnet strictly isolated. Never configure mainnet RPC URLs or live custody keys in this repository or its Fly apps.
