# TSIX System Design

Status: Decided (M2 selection gate consolidated in [ADR 0053](../adr/0053-consolidated-platform-architecture.md))
Scope: Capstone MVP, production-shaped, Solana devnet

TSIX is a B2B service company. It gives businesses moving into web3 two products:

1. **TSIX Payments**: stablecoin payment processing, on/off-ramps, provider routing, subscriptions, settlement and reconciliation, delivered as APIs, SDKs and plugins.
2. **TSIX Agent Controls**: identity, budgets, permissions, inspection, approvals and execution for AI agents that spend money, including an MCP server.

Each product can be sold and run on its own. An agent can pay a TSIX merchant, but only through the same public interfaces any other client uses.

Source of truth for scope: the team specification "Stablecoin and Agent Payment Infrastructure" (Team 6, Dake, Alex and Jeremy, 20 November 2026). Where this document and the specification differ, the specification wins for the capstone.

---

## 0. Two phases: capstone, then platform

| Phase | What it proves | Governed by |
|---|---|---|
| **Phase 1: Capstone** (two weeks) | An organization pays a merchant in a test stablecoin through a registered agent. The owner reviews and co-signs the exact transaction, and the program records a receipt under a unique payment ID. | Spec REQ-01 to REQ-18, instruction cards IX-01 and IX-02 |
| **Phase 2: Platform** | The full business: stablecoin payments and agent spending controls as two independent products that interoperate | This document, with all M2 build-versus-buy gates decided (section 0.3, [ADR 0053](../adr/0053-consolidated-platform-architecture.md)) |

The capstone program is the first on-chain building block of the platform, not a throwaway. Its receipt PDA and its owner-and-agent co-signing model carry forward into the platform's execution receipt and approval designs.

### 0.1 Capstone program: `tsix_agent_payments`

| Item | Spec |
|---|---|
| Actors | Organization owner (signs registration and every execution, pays rent, owns source tokens); agent (separate real wallet, co-signs execution); merchant (owns the destination, does not sign) |
| IX-01 `register_agent(agent: Pubkey)` | Signer: owner. Creates `AgentRegistration` PDA `["agent", owner, agent]` {owner, agent, bump}. Rejects owner as agent and duplicate registration. REQ-01 to REQ-04. |
| IX-02 `execute_payment(payment_id: [u8;16], merchant: Pubkey, amount: u64, expires_at: i64)` | Signers: owner and agent. Verifies registration, the fixed test mint (pinned at build time), source owned by owner, destination owned by merchant, amount > 0, not expired, not self-payment, sufficient balance, unused payment ID. Creates `PaymentReceipt` PDA `["receipt", owner, payment_id]`, then `TransferChecked` with the owner as authority, in the same transaction. REQ-05 to REQ-18. |
| Accounts | No update or close instructions for either PDA |
| Errors | `OwnerCannotBeAgent`, `AgentAlreadyRegistered`, `AgentNotRegistered`, `ZeroAmount`, `PaymentExpired`, `PaymentAlreadyCompleted`, `UnsupportedMint`, `WrongSourceOwner`, `WrongDestinationOwner`, `SelfPayment`, `InsufficientSourceBalance` |
| Invariant | REQ-18: no receipt without its matching transfer. Verified by a seeded sequence fuzz test (`tests/req_18_fuzz.rs`, `mise run fuzz`) over registrations, payments, replays, invalid terms and transfers the token program refuses (frozen accounts). |
| Off-chain | A TS client decodes the message, shows both signers the full terms, verifies the signed message matches the preview, submits, and checks the confirmed transfer against the receipt. |
| Out of scope | Budgets, sessions, standing delegation, revocation and rotation, MCP, routing, ramps, live funds |

### 0.2 Team ownership

| Owner | Area | Code paths |
|---|---|---|
| Dake | Payment providers, orchestration, settlement, reconciliation | `services/payments-core`, `contracts/openapi/payments.v1.yaml` |
| Alex | Agent identity, policy enforcement, approval, MCP | `services/agent-control`, `apps/mcp-server`, `sdks/` |
| Jeremy | On-chain protocol comparison, delegated authority, interoperability | `programs/`, `crates/`, evaluation spikes |

CODEOWNERS and `owner:*` labels mirror this table.

### 0.3 Build-versus-buy gate (decided)

The spec says: compose existing payment protocols, wallet permissions and accounting infrastructure; build only the interfaces and coordination logic; evaluate existing implementations before adding a new Solana program. Every M2 selection gate has completed and every gated component below is **decided**, consolidated in [ADR 0053](../adr/0053-consolidated-platform-architecture.md).

| Capability | Decision (decided) | Dropped / deferred alternative | ADR |
|---|---|---|---|
| Agent spending limits, roles, revocation | **Swig** (`swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`) via internal adapter in `services/agent-control` (`AC-03`, `AC-04`) | Custom `tsix_agent_vault` program (deferred for MVP) | [ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md), [ADR 0049](../adr/0049-agent-control-solana-rpc-client.md) |
| Recurring payments | **Solana Subscriptions** (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`) via `crates/tsix_subscriptions` (`PP-03`) and `payments-core` keeper (`PC-17`) | Custom `SubVault` and `SubAuthority` in `tsix_payments` (dropped for MVP) | [ADR 0016](../adr/0016-recurring-subscriptions-vs-custom.md) |
| Metered sessions | **Payment Channels v1** (`CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX`), post-MVP (`X-02`) | Custom payment-channel program (not built) | [ADR 0047](../adr/0047-payment-channels-metered-sessions.md) |
| Agent payment protocols (x402, MPP, AP2) and MCP payments | **Pay Kit** client reuse where wire contracts match; **Pay CLI** as sandbox reference; external facilitator for compatible direct transfers (TSIX facilitator only if `X-01` proves program-tx incompatibility); AP2 deferred; `AP-04`..`AP-06` use TSIX public APIs | Building all protocol clients custom | [ADR 0018](../adr/0018-agent-payment-protocols.md), [ADR 0019](../adr/0019-mcp-server-design.md) |
| Fee payment / gasless | **Kora** (`v3.0.0`, `@solana/kora@0.3.0`) as external JSON-RPC 2.0 sidecar relayer with Turnkey signer backend | Custom relayer in `payments-core` (dropped) | [ADR 0046](../adr/0046-kora-fee-payer-relayer.md) |
| Provider routing and connectors | **Go routing engine** inside `services/payments-core/internal/routing` (`PC-13`) | Hyperswitch server or `euclid` crate extraction (rejected) | [ADR 0052](../adr/0052-payment-routing-engine.md) |
| Ledger and reconciliation | **PostgreSQL double-entry ledger** inside `services/payments-core` (`PC-06`) | Formance ledger (rejected for MVP due to rollback atomicity) | [ADR 0014](../adr/0014-ledger-postgres-vs-formance.md) |
| One-time payment intent settlement | **`tsix_payments`** Anchor program (`9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1`) for one-shot `PaymentIntent` PDAs (`PP-01`) | Plain SPL transfer with Solana Pay reference only (allows duplicate settlement) | [ADR 0040](../adr/0040-direct-payment-intent-rail.md), [ADR 0051](../adr/0051-sbpf-v3-for-devnet-deploys.md) |
| Escrow and disputes (`PP-02`) | **Deferred for MVP** (gap recorded in [PP-02 escrow gap analysis](../research/pp-02-escrow-gap.md); one-shot payments use `tsix_payments` and metered sessions use Payment Channels v1) | Custom `Escrow` PDA in `tsix_payments` (dropped for MVP) | [ADR 0053](../adr/0053-consolidated-platform-architecture.md) |
| Payment requests | **Solana Pay** used directly | None | [ADR 0006](../adr/0006-product-independence.md), [ADR 0040](../adr/0040-direct-payment-intent-rail.md) |

Selection gate record ([ADR 0025](../adr/0025-build-vs-buy-gate.md)): each spike recorded repository, license, pinned commit, SDK version, network, observed program ID and runnable test evidence in `docs/research/` before closing its ADR.

**Research question outcome (spec Experiments 1 to 4):** `RS-08` through `RS-11` completed. [RS-10](../research/rs-10-shared-exposure.md) and [ADR 0050](../adr/0050-lean-formal-proofs.md) verified shared exposure across direct payments and Payment Channels v1 sessions under Swig `TokenLimit` and `AuthorizationLock`, confirming that Swig enforces the combined ceiling while `withdrawPayer` refunds do not replenish `TokenLimit` spend counters.

### 0.4 Shared service contracts

The spec defines six versioned records that the two services exchange. They become JSON Schemas in `contracts/events/` and shape both OpenAPI specs.

| Record | Purpose |
|---|---|
| Payment intent | Intent ID, organization, amount (integer base units), asset, network, destination, purpose, expiry, idempotency reference, payment mode. A material change creates a new revision. |
| Provider quote | Candidate route with amounts, fees, validity and provider reference. Not a settlement record. |
| Authorization decision | Evaluated intent revision, policy version, agent, decision, reason, expiry. A rejection is distinct from a pending approval. |
| Financial commitment | Outstanding exposure: maximum, settled, unresolved, closure evidence |
| Execution receipt | Intent reference, rail, operation reference, signature, outcome, timestamps, verification evidence. Provider acceptance is provisional until settlement evidence exists. |
| Reconciliation record | Links intent, commitment, provider result, settlement receipt and ledger event. Mismatches, duplicates and unresolved operations are distinct cases. Corrections keep the original evidence. |

Boundary from the spec: an off-chain approval or ledger entry is not proof of on-chain enforcement. An unresolved transfer is never reported as failed just because a request timed out, and an ambiguous payment is never retried on another provider until its first outcome is reconciled.

---

## 1. Fixed decisions

| Area | Decision |
|---|---|
| Chain | Solana only, Anchor programs, devnet for the MVP |
| Custody | Non-custodial. Funds live in program-owned PDAs or customer wallets. Agents sign with scoped session keys held by Turnkey (MPC). TSIX never holds raw private keys. |
| Stablecoins | USDC and USDT (classic SPL Token) and USDG (Token-2022 with mint close, permanent delegate, zero transfer fee, confidential transfer, an inactive transfer hook extension and metadata). All token code goes through `token_interface`. |
| Ramps | Circle Mint first, behind a `RampProvider` interface |
| Hosting | Docker Compose locally, Fly.io for deploys |
| Repo | One polyglot monorepo, team of three with code owners |
| Agent guardrails | `AGENTS.md` holds the rules; each `CLAUDE.md` imports it with `@AGENTS.md` |

---

## 2. Components and why each exists

```mermaid
flowchart LR
  subgraph Clients
    M[Merchant backend]
    A[AI agent]
    H[Human approver]
  end

  subgraph Payments["TSIX Payments (Go)"]
    PC[payments-core<br/>API + ledger + jobs]
    PDB[(Postgres: payments)]
  end

  subgraph Agents["TSIX Agent Controls (Rust)"]
    AC[agent-control<br/>policy, inspection, execution]
    ADB[(Postgres: agents)]
    MCP[mcp-server<br/>TypeScript]
  end

  subgraph Chain["Solana"]
    SWIG[Swig wallet program]
    PP[tsix_payments]
    SUBS[Solana Subscriptions]
    TK[SPL Token / Token-2022]
  end

  IDX[chain-indexer<br/>Rust]
  KORA[Kora relayer sidecar]
  TURN[Turnkey MPC]
  CIRCLE[Circle Mint]
  JUP[Jupiter Swap v2]

  M -->|REST + SDK| PC
  A -->|MCP| MCP --> AC
  A -->|SDK| AC
  A -->|create payment request| PC
  H -->|magic link, wallet sign| SWIG

  PC --- PDB
  AC --- ADB
  AC -->|sign| TURN
  PC -->|crank / refunds sign| TURN
  AC -->|relay| KORA
  PC -->|relay| KORA
  AC -->|execute_payment| SWIG --> TK
  PC -->|build tx| PP --> TK
  PC -->|keeper pull| SUBS --> TK
  PC --> CIRCLE
  PC --> JUP
  Chain -->|Helius webhooks / Yellowstone| IDX
  IDX -->|signed event delivery| PC
  IDX -->|signed event delivery| AC
```

| Component | Language / stack | Why this choice |
|---|---|---|
| Swig (`swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`) | External Solana program (adapted in `agent-control`) | Decided by [ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md). Audited programmable wallet enforcing per-agent roles, token limits, session keys and immediate revocation on-chain without building a custom vault program. |
| `programs/tsix_payments` (`9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1`) | Rust, Anchor 1.2 (SBPF V3) | Decided by [ADR 0040](../adr/0040-direct-payment-intent-rail.md) and [ADR 0051](../adr/0051-sbpf-v3-for-devnet-deploys.md). One-shot `PaymentIntent` PDAs guarantee each intent settles at most once with exact fee splits and cryptographic reconciliation anchors. |
| Solana Subscriptions (`De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`) | External Solana program + `crates/tsix_subscriptions` | Decided by [ADR 0016](../adr/0016-recurring-subscriptions-vs-custom.md). Audited `SubscriptionAuthority`, `Plan` and `SubscriptionDelegation` PDAs replace custom `SubVault`/`SubAuthority` for MVP. |
| Payment Channels v1 (`CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX`) | External Solana program (post-MVP `X-02`) | Decided by [ADR 0047](../adr/0047-payment-channels-metered-sessions.md). Audited escrow-and-voucher settlement for `RS-10` shared exposure and post-MVP metered sessions. |
| Kora (`v3.0.0`, `@solana/kora@0.3.0`) | External JSON-RPC 2.0 sidecar relayer | Decided by [ADR 0046](../adr/0046-kora-fee-payer-relayer.md). Provides gasless fee sponsorship and simulation-backed fee-payer drainage guards with Turnkey signer support. |
| `crates/tsix_common` | Rust library (not deployed) | Shared on-chain helpers and mint/token utilities across TSIX Rust crates. |
| `services/payments-core` | Go 1.25, chi + oapi-codegen strict server, sqlc + pgx, River | The workload is I/O-heavy: provider calls, webhooks, Go routing engine ([ADR 0052](../adr/0052-payment-routing-engine.md)) and job scheduling. Go gives a simple concurrency model and one static binary. River jobs commit in the same Postgres transaction as double-entry ledger writes (`InsertTx`, [ADR 0014](../adr/0014-ledger-postgres-vs-formance.md)), giving exactly-once side effects without a second stateful system. |
| `services/agent-control` | Rust, Axum, sqlx, utoipa | Decodes, simulates and builds Swig transactions via an internal adapter ([ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)) and reads Swig accounts over JSON-RPC ([ADR 0049](../adr/0049-agent-control-solana-rpc-client.md)). Ed25519 and transaction decoding are native. |
| `services/chain-indexer` | Rust, Tokio | Ingests Helius webhooks (MVP) and Yellowstone gRPC (later). Decodes `tsix_payments` and Solana Subscriptions self-CPI events and classifies Swig transactions by discriminator and token balance deltas. Delivers HMAC-signed events to each subscribing service. |
| `apps/mcp-server` | TypeScript, MCP SDK v2, Hono | The MCP TypeScript SDK is the reference implementation. Stateless Streamable HTTP (spec 2026-07-28) plus stdio ([ADR 0019](../adr/0019-mcp-server-design.md)). Holds no keys. |
| `sdks/ts` | TypeScript, generated by `@hey-api/openapi-ts` | Most merchant backends and agent frameworks (Vercel AI SDK, [ADR 0041](../adr/0041-vercel-ai-sdk-adapter.md)) are JS. |
| `sdks/python` | Python, generated by `openapi-python-client`, managed by uv | Most agent frameworks (OpenAI Agents SDK, [ADR 0042](../adr/0042-openai-agents-sdk-adapter.md), LangChain) are Python. |
| `clients/agent-payments`, `clients/payments` | Codama output (TS for `@solana/kit`, Rust) | One IDL feeds every client ([ADR 0026](../adr/0026-codama-clients-and-kit.md)). Clients are never edited by hand. |
| `apps/landing` | Astro 6, static, Tailwind v4 | Marketing only. Ships zero client JS and uses the same Node toolchain. |
| Postgres 16 | One cluster, **separate databases** per service | ACID double-entry ledger ([ADR 0014](../adr/0014-ledger-postgres-vs-formance.md)). The separate databases keep the two products independent. |
| Turnkey | MPC signer with a policy engine | Non-custodial ([ADR 0010](../adr/0010-non-custodial-turnkey.md)). Its policies are a second enforcement layer (allowed program IDs, destinations) on top of on-chain rules. A local keypair signer is used in dev. |
| mise | Toolchain pins and task runner | Works on Windows without `make` or bash, and pins Rust, Go, Node, Python, Solana and Anchor in one file. |

### Considered and rejected

| Option | Why rejected |
|---|---|
| Custom `tsix_agent_vault` program for MVP | Duplicates audited Swig custody, limits, sessions and revocation; deferred per [ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md). |
| Custom `SubVault` / `SubAuthority` in `tsix_payments` | Duplicates audited Solana Subscriptions delegation and plans; dropped for MVP per [ADR 0016](../adr/0016-recurring-subscriptions-vs-custom.md). |
| Custom `Escrow` PDA in `tsix_payments` for MVP (`PP-02`) | Duplicates non-dispute custody of Payment Channels v1 and lacks product/custody answers on timeout default and arbiter ownership; deferred per [PP-02](../research/pp-02-escrow-gap.md) and [ADR 0053](../adr/0053-consolidated-platform-architecture.md). |
| Custom fee-payer relayer in `payments-core` | Duplicates Kora's simulation-backed CPI and drainage guards; dropped per [ADR 0046](../adr/0046-kora-fee-payer-relayer.md). |
| Hyperswitch routing server or `euclid` crate | Zero Solana SPL/Token-2022, Jupiter or Circle Mint connectors; adds Rust/Redis footprint and breaks integer base-unit / fail-closed invariants; rejected per [ADR 0052](../adr/0052-payment-routing-engine.md). |
| Formance ledger for MVP | Application transaction rollback leaves already-committed Formance postings in place; rejected for MVP in favor of Postgres double-entry ledger per [ADR 0014](../adr/0014-ledger-postgres-vs-formance.md). |
| NATS JetStream event bus | An extra stateful machine on Fly with little to carry. Outbox plus River relay plus `LISTEN/NOTIFY` covers the MVP. The relay can move to NATS later without changing producers. |
| Temporal / Restate | Temporal is heavy to run alone. Restate adds a second durable store that can drift from the ledger. River lives inside the ledger database. |
| Protobuf (buf) for events | Webhooks and the indexer already speak JSON. JSON Schema in `contracts/events` avoids another toolchain. |
| One TypeScript backend for everything | Loses compile-time type sharing with the Anchor programs and makes ledger correctness weaker. |
| Microservices per bounded context | Too much operational load for a small team. Bounded contexts are Go packages inside one deployable. |
| A custodial model | Would trigger money-transmitter licensing and puts customer funds at risk. |
| solana-bankrun for tests | Deprecated since March 2025. Use LiteSVM, Mollusk and Surfpool instead. |

---

## 3. System boundaries and independence

| Rule | Detail |
|---|---|
| Separate data | payments-core and agent-control each own their database. No cross-database queries. |
| Public coupling only | agent-control talks to payments-core only through the public OpenAPI, with a restricted API key, exactly like a merchant would. |
| Shared payment language | The link between the two products is a standard payment request: Solana Pay (recipient, amount, mint, reference) or x402 `PaymentRequirements`. |
| One-way program call | Swig agent roles may call `tsix_payments` (`pay_intent`) when allowlisted in the Swig role's `Program` permission. There is no crate dependency in either direction. `tsix_payments` knows nothing about agents. |
| Shared infra is the indexer | `chain-indexer` is a platform component. It delivers signed events to registered consumers and holds no business logic. |

### Agent pays a TSIX merchant

```mermaid
sequenceDiagram
  participant Agent
  participant PC as payments-core
  participant AC as agent-control
  participant T as Turnkey
  participant SOL as Solana (Swig / tsix_payments)
  participant IDX as chain-indexer

  Agent->>PC: POST /v1/payment_intents (merchant creates it, or agent with intents:write)
  PC-->>Agent: payment request {recipient, mint, amount, reference, expires_at}
  Agent->>AC: POST /v1/intents (Ed25519-signed, Idempotency-Key, external_ref = reference)
  AC->>AC: decode, simulate, check policy mirror
  alt under approval threshold
    AC->>T: sign Swig execute transaction (session key)
    T-->>AC: signature (Turnkey policy allows Swig / allowlisted programs only)
    AC->>SOL: send (via Kora relayer if gasless)
  else needs approval
    AC->>AC: create pending approval bound to exact terms
    AC-->>Agent: approval_required + approval URL
  end
  SOL-->>IDX: settlement event / Swig transfer delta
  IDX->>PC: signed event delivery
  IDX->>AC: signed event delivery
  PC->>PC: match by canonical PDA / reference, ledger pending -> available at finalized
  PC-->>Agent: webhook / status = succeeded
```

---

## 4. On-chain design (decided)

All Phase 2 on-chain components have cleared the build-versus-buy gate (section 0.3, [ADR 0053](../adr/0053-consolidated-platform-architecture.md)). TSIX builds only one Phase 2 Anchor program (`tsix_payments` for one-shot payment intent settlement) and composes audited external Solana programs for agent enforcement, recurring billing, and post-MVP metered sessions.

### Decided programs and accounts

**`tsix_payments` (custom Anchor program, decided by [ADR 0040](../adr/0040-direct-payment-intent-rail.md), devnet `9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1`)**

| Account | Seeds | Purpose |
|---|---|---|
| PayConfig | `["config"]` | Admin, guardian, mint registry, protocol fee, treasury |
| Merchant | `["merchant", authority]` | Settlement owner, fee override, status |
| PaymentIntent | `["intent", merchant, intent_id]` | Gross amount, fee, mint, reference, status, expiry. Paid at most once; paid and cancelled PDAs remain allocated permanently. |

`intent_id` is a UUIDv7 value generated by payments-core, so every `PaymentIntent` address can be derived off-chain before a transaction is built. `Escrow` ([PP-02 gap analysis](../research/pp-02-escrow-gap.md)), `Plan`, `Subscription`, `SubAuthority`, and `SubVault` are **not** built in `tsix_payments` for MVP.

**Swig (external program, decided by [ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md), devnet `swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`)**

Replaces the `tsix_agent_vault` fallback for MVP. `services/agent-control` (`AC-03`, `AC-04`) encodes Swig instructions internally without linking AGPL-3.0 `swig-sdk`, enforcing per-agent roles, per-mint `TokenLimit` / `TokenRecurringLimit` (slot windows), `TokenDestinationLimit` (per merchant ATA), `Program` allowlists, `Ed25519Session` keys, immediate `RemoveAuthorityV1` revocation, and `AuthorizationLock` for shared exposure (`RS-10`). `tsix_agent_vault` is deferred and revisited only if depth-3 ancestor-charging delegation or custom on-chain approval PDAs become mandatory.

**Solana Subscriptions (external program, decided by [ADR 0016](../adr/0016-recurring-subscriptions-vs-custom.md), devnet `De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44`)**

Replaces custom `SubVault` and `SubAuthority` for MVP. Adapted through `crates/tsix_subscriptions` (`PP-03`) and `services/payments-core` (`PC-17`), using `SubscriptionAuthority`, `Plan`, `SubscriptionDelegation`, `FixedDelegation`, and `RecurringDelegation` on SPL Token and Token-2022 mints. Keeper fees are folded into `amount_per_period = invoice_amount + keeper_fee` with both merchant and keeper whitelisted in `Plan.destinations`, pulled atomically in one transaction with reconciliation detection in `PC-17`.

**Payment Channels v1 (external program, decided by [ADR 0047](../adr/0047-payment-channels-metered-sessions.md), devnet `CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX`)**

Selected for `RS-10` shared-exposure verification and post-MVP metered sessions (`X-02`). Channel watermarks (`deposit`, `settled`, `payout_watermark`) map directly to TSIX's `Financial commitment` record.

### Key rules

- **Budgets:** amounts are integer base units paired with their canonical mint ([ADR 0005](../adr/0005-money-representation.md)). Swig enforces per-mint limits on-chain; cross-mint USD normalization and rolling 24h/30d rings are off-chain mirrors clearly marked outside on-chain enforcement ([ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)).
- **Approvals:** high-value or policy-flagged agent intents bind to owner co-signatures (capstone model) or Swig `ProgramExec` / multisig roles (`AC-08`, [ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)) rather than a custom `PendingApproval` PDA.
- **Token-2022:** each mint's transfer-hook program is pinned in config; a mint whose hook extension has no program id (USDG on 2026-12-09, [PP-04](../research/pp-04-mints.md)) has no hook. If the hook changes or the fee exceeds `max_fee_bps`, execution fails closed. Net amounts come from token balance deltas.
- **Kill switches:** Swig `RemoveAuthorityV1` revokes an agent role immediately on-chain while owner authority retains full withdrawal access. In `tsix_payments`, the guardian can pause and the admin unpauses.
- **Recurring payments:** Solana Subscriptions handles the single-delegate-per-ATA constraint via one `SubscriptionAuthority` per `(subscriber, mint)` ([ADR 0016](../adr/0016-recurring-subscriptions-vs-custom.md)). `payments-core` runs the River periodic keeper (`PC-17`) enforcing full-cycle-or-nothing pulls and dunning transitions (`active -> past_due -> canceled`).
- **Events:** `tsix_payments` and Solana Subscriptions emit self-CPI events (`emit_cpi!` / `EVENT_IX_TAG`). `chain-indexer` decodes those events and classifies Swig transactions by instruction discriminator and token balance deltas ([ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)).
- **Upgrades:** `tsix_payments` upgrade authority is a Squads v4 multisig, builds target SBPF V3 ([ADR 0051](../adr/0051-sbpf-v3-for-devnet-deploys.md)), builds are verifiable, and the IDL is published through the Program Metadata Program.
- **Testing:** LiteSVM for unit and policy-branch tests (with a Token-2022 mint that mirrors USDG), Mollusk for compute-unit benchmarks, proptest for window math, Surfpool for end-to-end runs.

---

## 5. Payments core

**Bounded contexts** (Go packages, one binary): `merchants`, `intents`, `ledger`, `routing`, `ramps`, `subscriptions`, `settlement`, `recon`, `webhooks`, `compliance`.

### Ledger ([ADR 0014](../adr/0014-ledger-postgres-vs-formance.md))

- **Integrity:**
  - Double-entry, append-only.
  - A deferred constraint trigger checks that entries sum to zero per transaction and mint.
  - UPDATE and DELETE are revoked on entries.
- **Units:** amounts are `bigint` base units and always stored with their mint.
- **Accounts:** `merchant_pending`, `merchant_available`, `payer_clearing`, `ramp_in_transit`, `fees`, `swap_slippage`.
- **Custody:** the ledger mirrors funds held in client vaults and never holds funds itself.

### Payment intent states

```
requires_payment -> processing (confirmed) -> succeeded (finalized)
                 -> requires_action (ramp waiting on fiat)
                 -> expired | canceled | failed
succeeded -> refund_pending -> refunded
```

Transitions use optimistic locking: `UPDATE ... WHERE status = $from AND version = $v`.

### Idempotency and exactly-once

- **Idempotency key:** `Idempotency-Key` is required on every POST and stored with a request hash for 24 hours.
  - Same key with a different body returns 422.
  - A key still in progress returns 409.
  - A finished key replays the stored response.
- **Handlers:** handlers only write state and enqueue jobs, in one transaction.
- **External calls:** all external calls run in River jobs with deterministic downstream idempotency keys.
- **Transaction submission:** the signature is persisted before broadcast. A transaction is rebuilt only after its blockhash expires with no landed signature.

### Routing ([ADR 0052](../adr/0052-payment-routing-engine.md))

Implemented as a focused Go routing engine inside `services/payments-core/internal/routing` (`PC-13`) with narrow `RouteProvider` and `RampProvider` interfaces. Gasless fee relaying runs through the Kora JSON-RPC 2.0 sidecar ([ADR 0046](../adr/0046-kora-fee-payer-relayer.md)).

| Case | Route | Notes |
|---|---|---|
| Payer pays in the mint the merchant settles in | `direct` (`pay_intent` or a Solana Pay transfer with the reference key) | Token-2022 hook accounts resolved |
| Different stablecoin | `swap` (Jupiter Swap v2 `/build` instructions and the payment in one atomic transaction) | Jupiter is mainnet-only, so devnet uses `MockSwapProvider` |
| Fiat in or out | `ramp_in` / `ramp_out` via Circle Mint | Circle sandbox wires can take about 15 minutes |

Candidate routes are ranked by fee, expected slippage and provider health. Each provider has a circuit breaker. A failed attempt creates a new attempt on the next route; the intent amount never changes.

### Settlement and reconciliation

- **Ledger timing:** an event at `confirmed` posts `payer_clearing -> merchant_pending`. At `finalized` the funds move to `merchant_available`. A signature that disappears gets a reversing transaction and opens a break; entries are never deleted.
- **Three-way match:** compares the ledger, on-chain state and Circle statements. It runs hourly (incremental) and nightly (full).
- **Break kinds:** `missing_on_chain`, `unexpected_on_chain`, `amount_mismatch`, `provider_missing`, `balance_drift`. An admin API resolves them, and any adjustment is a new ledger transaction.

### Merchant-facing surface

- **API keys:** `sk_test_` / `sk_live_` keys, stored as SHA-256 hashes, with scopes.
- **Signed requests:** HMAC request signing is required for `payouts:write`.
- **Webhooks:** outbound webhooks follow the Standard Webhooks spec and are delivered by River jobs with backoff for about 3 days.
- **Rate limiting:** a GCRA limiter per key.
- **Compliance:** `ScreeningProvider` (Noop plus Chainalysis sanctions API) and `KYBProvider` interfaces. A travel-rule record is written for transfers of $3k or more.

### x402 (post-MVP epic, [ADR 0018](../adr/0018-agent-payment-protocols.md))

Reuse Pay Kit client interfaces where adapters preserve the wire contract, and keep an external facilitator for compatible direct transfers. `X-01` tests program-mediated transactions; `payments-core` implements its own x402 facilitator (`/verify`, `/settle`, `/supported`) only if the external facilitator rejects that transaction shape. AP2 is deferred. A TS middleware lets merchants charge agents per API call.

---

## 6. Agent control

### Identity has three layers

1. **On-chain:** a Swig role and `Ed25519Session` key with per-mint spending limits ([ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)). The owner can revoke it immediately via `RemoveAuthorityV1`.
2. **API:** an Ed25519 request key ([ADR 0020](../adr/0020-agent-request-auth.md)). Each request is signed over method, path, body hash, timestamp and nonce; replays are rejected within a 5-minute nonce window.
3. **Signer:** a Turnkey sub-org per organization and a non-root user per agent ([ADR 0010](../adr/0010-non-custodial-turnkey.md)). Its policy allows only Swig, allowlisted payment programs and ComputeBudget.

### Policy source of truth

On-chain Swig accounts are authoritative ([ADR 0007](../adr/0007-onchain-authoritative.md)). Postgres `policy_mirror` is filled by the indexer and tagged with a slot. It is used for fast pre-checks and responses. If the mirror is stale, agent-control re-reads the Swig account over Solana JSON-RPC (`reqwest`, [ADR 0049](../adr/0049-agent-control-solana-rpc-client.md)). The Swig program enforces the rules again regardless.

### Inspection pipeline (runs before every signature)

1. Decode every instruction against known IDLs. Reject any unknown program.
2. Validate the mint against the registry.
3. Pre-check the policy: per-tx limit, window, allowlist, expiry.
4. Simulate and compare token balance deltas with the intended amount.
5. Return a verdict: `allow`, `needs_approval` or `deny`.

### Approvals and audit

- **Approvals:** a pending approval record binds the exact payment terms (`AC-08`, [ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)), and the owner gets an HMAC-signed webhook plus a single-use magic link. The link opens a minimal page served by agent-control that builds the owner co-signed or Swig approval transaction for the owner's wallet to sign. SDK and MCP clients poll `GET /approvals/{id}`.
- **Audit:** an append-only, hash-chained `audit_events` table records every request, verdict, signature and approval. A verify task detects tampering.

### MCP server tools

| Tool | Maps to | Kind |
|---|---|---|
| `get_budget`, `list_policies` | agent-control | read-only |
| `create_payment_request` | payments-core | write |
| `inspect_payment` | agent-control dry run | read-only |
| `pay` | agent-control `POST /intents` | destructive; returns `input_required` with the approval URL when approval is needed |
| `get_payment_status`, `get_approval_status`, `list_transactions` | both | read-only |
| `pay_x402_resource` | x402 client to agent-control | destructive (post-MVP) |

No MCP tool takes keys, edits policy or accepts arbitrary transactions. A compromised MCP server is still bounded by the on-chain limits, the Turnkey policy and the approval PDAs.

---

## 7. Contracts and code generation

```
contracts/openapi/payments.v1.yaml        -> oapi-codegen (Go server), hey-api (TS), openapi-python-client (Py)
contracts/openapi/agent-control.v1.yaml   -> checked against utoipa output; TS/Py SDKs
contracts/events/*.schema.json            -> webhook and indexer payloads
target/idl/*.json (Anchor)                -> Codama -> clients/{vault,payments}/{js,rust}
```

`mise run gen` regenerates everything. CI runs `gen:check` and fails on any diff. Generated directories are read-only for humans and agents.

---

## 8. Repository layout

```
TSIX/
  AGENTS.md  CLAUDE.md  README.md  mise.toml  .editorconfig
  Anchor.toml  Cargo.toml (workspace)  go.work  pnpm-workspace.yaml  pyproject.toml (uv workspace)
  .claude/{settings.json, rules/, skills/, hooks/}
  .github/{workflows/, pull_request_template.md, ISSUE_TEMPLATE/}
  docs/{architecture/, adr/, runbooks/, roadmap.md}
  contracts/{openapi/, events/}
  programs/
    tsix_agent_payments/              # Phase 1 capstone program (REQ-01 to REQ-18)
    tsix_payments/                    # Decided Phase 2 one-shot payment intent program (ADR 0040)
                                      # (tsix_agent_vault deferred per ADR 0015)
  crates/
    tsix_common/                      # shared on-chain helpers
    tsix_subscriptions/               # Solana Subscriptions adapter (ADR 0016, PP-03)
  services/{payments-core/ (Go), agent-control/ (Rust), chain-indexer/ (Rust)}
  apps/{mcp-server/ (TS), landing/ (Astro)}
  sdks/{ts/, python/}
  clients/
    agent-payments/{js/, rust/}       # Codama output for the capstone program, generated
    payments/{js/, rust/}             # Codama output for tsix_payments, generated
  tools/scripts/                      # Node .mjs, cross-platform
  deploy/{compose.yaml, fly/}
  tests/e2e/                          # cross-system Surfpool + services
```

---

## 9. Engineering rules (enforced by AGENTS.md, hooks and CI)

- **Money:**
  - Amounts are integer base units: `u64` / `BIGINT` / string in JSON. Never floats.
  - A mint always travels with its amount.
- **Idempotency:** every mutating endpoint is idempotent.
- **Source of truth:** on-chain state is authoritative and off-chain copies are mirrors.
- **Generated code:** generated directories are never edited by hand.
- **Secrets:** never log secrets, keys or PII.
- **Environments:** mainnet is never touched from dev tooling.
- **Dependencies:** adding a dependency or service requires an ADR.
- **Tests:** every change ships tests. Program changes need LiteSVM tests.
- **Commits:** Conventional Commits, with no AI attribution, em dashes or emojis.

---

## 10. Environment gaps on the current dev machine

| Tool | Installed | Required | Action |
|---|---|---|---|
| Anchor | 1.2.2 (via avm) | 1.2.x | Upgraded 2026-12-02 |
| Solana CLI (Agave) | 3.1.14 | 3.1.x | Upgraded; Anchor 1.2 builds against the v3 crates by default |
| mise | 2026.12.0 | latest | Installed |
| Go | 1.25.4 | 1.25 | OK |
| Rust | 1.92 | 1.92+ | OK |
| Node / pnpm | 22.14 / 10.18 | 22 / 10 | OK |
| Python / uv | 3.11 / 0.10 | 3.12+ / 0.10 | Consider 3.12 |
| Docker | 29.9 | any | OK |

---

## 11. Open risks

| Risk | Mitigation |
|---|---|
| USDG extension list came from one secondary source | Verified against the mainnet mint in [PP-04](../research/pp-04-mints.md); mirror mints reproduce the extensions and the hook extension has no program id |
| No official devnet USDT / USDG | Mirror mints on devnet created by `tools/scripts/mirror-mints.mjs` ([PP-04](../research/pp-04-mints.md)); only USDC is canonical (`4zMMC9...DncDU`) |
| MCP TS SDK v2 may still be beta | Check npm dist-tags and pin in an ADR |
| Codama Go renderer maturity | Spike issue; fall back to hand-written builders on `solana-go` |
| Budgets assume a 1:1 stablecoin peg | Documented in an ADR; a depeg circuit breaker is a post-MVP issue |
| Delegate mode can be overwritten by another app's approval | Collection fails safely, the subscription goes past_due, and the SDK prompts for re-approval |
