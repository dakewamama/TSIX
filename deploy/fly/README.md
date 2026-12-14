# Fly.io

One `fly.<service>.toml` per deployed service lives here:

- `fly.payments-core.toml`
- `fly.agent-control.toml`
- `fly.chain-indexer.toml`

Postgres runs as Fly Managed Postgres with separate `payments`, `agents`, and `indexer` databases. Secrets go through `fly secrets set`, never files in this repo. See `deploy/README.md` for the full list of required secrets, migration behavior, and deploy commands.
