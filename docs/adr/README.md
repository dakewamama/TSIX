# Architecture Decision Records

Every significant technical decision in TSIX is recorded here (see [0001](0001-record-architecture-decisions.md)).
Create a new record with the `new-adr` project skill or by copying [template.md](template.md).

Statuses: Proposed, Accepted, Superseded by NNNN, Rejected. Records marked Proposed are gated by an M2 evaluation spike and become Accepted or Superseded when that issue closes.

| ADR | Title | Status | Owner | Issue |
|---|---|---|---|---|
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions | Accepted | Team | F-06 |
| [0002](0002-polyglot-monorepo.md) | Polyglot monorepo layout | Accepted | Team | F-01 |
| [0003](0003-mise-toolchains-and-tasks.md) | mise for toolchains and tasks | Accepted | Team | F-02 |
| [0004](0004-contract-first-codegen.md) | Contract-first APIs and code generation | Accepted | Team | F-08 |
| [0005](0005-money-representation.md) | Money representation | Accepted | Team | F-11 |
| [0006](0006-product-independence.md) | Product independence through standard payment requests and shared records | Accepted | Team | F-11 |
| [0007](0007-onchain-authoritative.md) | On-chain state is authoritative; off-chain mirrors and approvals are not proof | Accepted | Team | F-06 |
| [0008](0008-capstone-program-scope.md) | Capstone program scope and co-signed payment model | Accepted | Jeremy | CP-01 |
| [0009](0009-anchor-agave-testing.md) | Anchor 1.2 and Agave 3.1 toolchain; LiteSVM, Mollusk and anchor fuzz for tests | Accepted | Jeremy | F-13 |
| [0010](0010-non-custodial-turnkey.md) | Non-custodial signing with Turnkey MPC and a local keypair in dev | Accepted | Alex | AC-06 |
| [0011](0011-go-payments-core.md) | Go for payments-core | Accepted | Dake | PC-01 |
| [0012](0012-rust-agent-control-indexer.md) | Rust for agent-control and chain-indexer | Accepted | Alex | AC-01 |
| [0013](0013-river-outbox-no-broker.md) | River jobs and transactional outbox instead of a message broker | Accepted | Dake | PC-07 |
| [0014](0014-ledger-postgres-vs-formance.md) | Ledger: Postgres double-entry versus Formance | Accepted | Dake | RS-07 |
| [0015](0015-agent-enforcement-swig-vs-vault.md) | Agent spending enforcement: Swig versus custom tsix_agent_vault | Accepted | Jeremy | RS-01 |
| [0016](0016-recurring-subscriptions-vs-custom.md) | Recurring payments: Solana Subscriptions versus custom SubVault and SubAuthority | Accepted | Jeremy | RS-02 |
| [0017](0017-routing-hyperswitch-vs-go.md) | Routing: Hyperswitch versus the Go routing engine | Superseded by 0052 | Dake | RS-06 |
| [0018](0018-agent-payment-protocols.md) | Agent payment protocols: Pay Kit reuse versus own x402 facilitator; AP2 deferred | Proposed (decided by RS-04) | Alex | RS-04 |
| [0019](0019-mcp-server-design.md) | MCP server: stateless Streamable HTTP, OAuth resource server, no keys | Accepted | Alex | AP-04 |
| [0020](0020-agent-request-auth.md) | Agent request authentication with Ed25519 signatures and nonces | Accepted | Alex | AC-02 |
| [0021](0021-idempotency-semantics.md) | Idempotency semantics | Accepted | Dake | PC-05 |
| [0022](0022-agents-md-guardrails.md) | AGENTS.md is canonical; CLAUDE.md imports it; hooks enforce rules | Accepted | Team | F-03 |
| [0023](0023-astro-landing.md) | Astro static landing page | Accepted | Team | L-03 |
| [0024](0024-release-strategy.md) | Release strategy | Accepted | Team | F-12 |
| [0025](0025-build-vs-buy-gate.md) | Build-versus-buy selection gate | Accepted | Jeremy | RS-12 |
| [0026](0026-codama-clients-and-kit.md) | Codama-generated program clients on @solana/kit | Accepted | Alexander | CP-08, CP-09 |
| [0027](0027-dependency-vulnerability-scanning.md) | Dependency vulnerability scanning with OSV-Scanner and Dependabot | Accepted | Alexander | F-10 |
| [0028](0028-json-schema-validation-ajv.md) | Validate contract schemas with Ajv | Accepted | Alexander | F-11 |
| [0029](0029-agent-control-postgres-migrations.md) | PostgreSQL migrations for Agent Control | Proposed | Alex | AC-01 |
| [0030](0030-capstone-chain-event-ingestion.md) | Capstone chain event ingestion | Proposed | Alex | IX-01 |
| [0031](0031-agent-identity-api.md) | Agent identity registration and request format | Proposed | Alex | AC-02 |
| [0032](0032-agent-control-audit-chain.md) | Agent Control audit chain | Proposed | Alex | AC-10 |
| [0033](0033-indexer-signed-delivery.md) | Durable chain event delivery | Proposed | Alex | IX-02 |
| [0034](0034-chain-event-consumer-inboxes.md) | Chain event consumer inboxes | Proposed | Alex | IX-02 |
| [0035](0035-turnkey-rust-client.md) | Turnkey Rust client for Agent Control | Proposed | Alex | AC-06 |
| [0036](0036-openapi-generation-toolchain.md) | Pin the OpenAPI generation toolchain | Proposed | Alex | F-08, PC-03, AP-02, AP-03 |
| [0037](0037-payments-versioned-sql.md) | Version Payments Core migrations and queries | Proposed | Alex | PC-02 |
| [0038](0038-payment-intent-http-contract.md) | Payment intent HTTP contract | Proposed | Alex | PC-03 |
| [0039](0039-payments-merchant-api-keys.md) | Merchant API keys for Payments Core | Proposed | Alex | PC-04 |
| [0040](0040-direct-payment-intent-rail.md) | Program settlement for one-time payment intents | Accepted | Jeremy | PP-01 |
| [0041](0041-vercel-ai-sdk-adapter.md) | Vercel AI SDK adapter as an optional SDK entry point | Accepted | Alex | AP-07 |
| [0042](0042-openai-agents-sdk-adapter.md) | OpenAI Agents SDK adapter for the Python SDK | Accepted | Alex | AP-08 |
| [0043](0043-mcp-stdio-read-credential.md) | MCP stdio read tool uses a merchant read key | Accepted | Alex | AP-04 |
| [0044](0044-mcp-http-oauth-resource-server.md) | MCP Streamable HTTP as an OAuth resource server | Accepted | Alex | AP-05 |
| [0045](0045-payments-rate-limits-and-tracing.md) | Payments Core rate limits and tracing | Accepted | Dake | PC-19 |
| [0046](0046-kora-fee-payer-relayer.md) | Fee payment and relayer: Kora sidecar versus custom payments-core relayer | Proposed | Jeremy | RS-05 |
| [0047](0047-payment-channels-metered-sessions.md) | Payment Channels v1 for metered sessions and shared exposure experiments | Proposed | Jeremy | RS-03 |
| [0048](0048-agent-budget-read-and-mcp-agent-credential.md) | Agent budget read endpoint and the MCP agent request key | Accepted | Alex | AP-04, AP-05 |
| [0049](0049-agent-control-solana-rpc-client.md) | Agent Control reads Swig policy over Solana JSON-RPC with reqwest | Accepted | Alex | AC-04 |
| [0050](0050-lean-formal-proofs.md) | Lean 4 for machine-checked spending authority proofs | Proposed | Dake | RS-10 |
| [0051](0051-sbpf-v3-for-devnet-deploys.md) | Build programs for SBPF V3 so devnet accepts deploys | Accepted | Alex | PP-01 |
| [0052](0052-payment-routing-engine.md) | Payment routing engine: Go routing engine in payments-core versus Hyperswitch | Accepted | Dake | RS-06 |
| [0053](0053-consolidated-platform-architecture.md) | Consolidated platform architecture decision | Accepted | Jeremy | RS-12 |
