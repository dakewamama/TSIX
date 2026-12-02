# Fly.io

One `fly.<service>.toml` per service lands here in L-01 (payments-core, agent-control, chain-indexer, mcp-server). Postgres runs as Fly Managed Postgres with separate `payments` and `agents` databases. Secrets go through `fly secrets`, never files in this repo.
