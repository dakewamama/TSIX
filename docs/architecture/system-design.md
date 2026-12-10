# TSIX System Design

Status: Draft for review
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
| **Phase 2: Platform** | The full business: stablecoin payments and agent spending controls as two independent products that interoperate | This document, gated by the build-versus-buy evaluation (section 0.3) |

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

### 0.3 Build-versus-buy gate

The spec says: compose existing payment protocols, wallet permissions and accounting infrastructure; build only the interfaces and coordination logic; evaluate existing implementations before adding a new Solana program. Every Phase 2 custom component below is therefore a **candidate**. It gets built only if the matching evaluation spike rejects the existing tool.

| Capability | Existing candidate (evaluate first) | TSIX custom fallback |
|---|---|---|
| Agent spending limits, roles, revocation | Swig (programmable wallet roles and limits) | `tsix_agent_vault` program (section 4) |
| Recurring payments | Solana Subscriptions (fixed and recurring delegation) | Subscriptions in `tsix_payments` (section 4) |
| Metered sessions | Payment Channels v1 (escrow plus vouchers) | Not designed; post-MVP |
| Agent payment protocols (x402, MPP, AP2) and MCP payments | Pay Kit, Pay CLI | Own x402 facilitator (section 5) |
| Fee payment / gasless | Kora | Relayer in payments-core |
| Provider routing and connectors | Hyperswitch (routing module or connector) | Go routing engine (section 5) |
| Ledger and reconciliation | Formance (double-entry ledger, connectors, reconciliation) | Postgres double-entry ledger (section 5) |
| Payment requests | Solana Pay | Used directly |

Selection gate, per the spec: record the repository, license, pinned commit, SDK version, network, observed program ID and runnable test evidence before adopting a dependency. Each decision becomes an ADR.

**Open research question (spec):** can one organizational budget stay consistent across an immediate payment and a metered session? Spec Experiments 1 to 4 (direct payment, delegated payment, shared exposure, reconciliation) are tracked as M2 issues.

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
    AV[tsix_agent_vault]
    PP[tsix_payments]
    TK[SPL Token / Token-2022]
  end

  IDX[chain-indexer<br/>Rust]
  TURN[Turnkey MPC]
  CIRCLE[Circle Mint]
  JUP[Jupiter Swap v2]

  M -->|REST + SDK| PC
  A -->|MCP| MCP --> AC
  A -->|SDK| AC
  A -->|create payment request| PC
  H -->|magic link, wallet sign| AV

  PC --- PDB
  AC --- ADB
  AC -->|sign| TURN
  PC -->|crank / refunds sign| TURN
  AC -->|execute_payment| AV --> TK
  PC -->|build tx| PP --> TK
  PC --> CIRCLE
  PC --> JUP
  Chain -->|Helius webhooks / Yellowstone| IDX
  IDX -->|signed event delivery| PC
  IDX -->|signed event delivery| AC
```

| Component | Language / stack | Why this choice |
|---|---|---|
| `programs/tsix_agent_vault` | Rust, Anchor 1.2 | Policy is enforced on-chain, so a compromised backend cannot exceed an agent's budget. |
| `programs/tsix_payments` | Rust, Anchor 1.2 | Intents, escrow and subscriptions as PDAs. The program checks amounts and reference keys, so reconciliation has cryptographic anchors. |
| `crates/tsix_common` | Rust library (not deployed) | One implementation of hook-aware `transfer_checked` and the mint registry, shared by both programs. Shared code, no deployment coupling. |
| `services/payments-core` | Go 1.25, chi + oapi-codegen strict server, sqlc + pgx, River | The workload is I/O-heavy: provider calls, webhooks and job scheduling. Go gives a simple concurrency model and one static binary. River jobs commit in the same Postgres transaction as ledger writes (`InsertTx`), which gives exactly-once side effects without a second stateful system. |
| `services/agent-control` | Rust, Axum, sqlx, utoipa | It decodes, simulates and builds transactions against the vault program. The Codama Rust client shares account types with the program, so drift fails at compile time. Ed25519 and transaction decoding are native. |
| `services/chain-indexer` | Rust, Tokio | Ingests Helius webhooks (MVP) and Yellowstone gRPC (later). The Rust clients for both are first-class, and Anchor events decode with the same Codama types. Delivers HMAC-signed events to each subscribing service. |
| `apps/mcp-server` | TypeScript, MCP SDK v2, Hono | The MCP TypeScript SDK is the reference implementation. Stateless Streamable HTTP (spec 2026-07-28) plus stdio. Holds no keys. |
| `sdks/ts` | TypeScript, generated by `@hey-api/openapi-ts` | Most merchant backends and agent frameworks (Vercel AI SDK) are JS. |
| `sdks/python` | Python, generated by `openapi-python-client`, managed by uv | Most agent frameworks (OpenAI Agents SDK, LangChain) are Python. |
| `clients/vault`, `clients/payments` | Codama output (TS for `@solana/kit`, Rust) | One IDL feeds every client. Clients are never edited by hand. |
| `apps/landing` | Astro 6, static, Tailwind v4 | Marketing only. Ships zero client JS and uses the same Node toolchain. |
| Postgres 16 | One cluster, **separate databases** per service | ACID double-entry ledger. The separate databases keep the two products independent. |
| Turnkey | MPC signer with a policy engine | Non-custodial. Its policies are a second enforcement layer (allowed program IDs, destinations) on top of the on-chain rules. A local keypair signer is used in dev. |
| mise | Toolchain pins and task runner | Works on Windows without `make` or bash, and pins Rust, Go, Node, Python, Solana and Anchor in one file. |

### Considered and rejected

| Option | Why rejected |
|---|---|
| NATS JetStream event bus | An extra stateful machine on Fly with little to carry. Outbox plus River relay plus `LISTEN/NOTIFY` covers the MVP. The relay can move to NATS later without changing producers. |
| Temporal / Restate | Temporal is heavy to run alone. Restate adds a second durable store that can drift from the ledger. River lives inside the ledger database. |
| Protobuf (buf) for events | Webhooks and the indexer already speak JSON. JSON Schema in `contracts/events` avoids another toolchain. |
| One TypeScript backend for everything | Loses compile-time type sharing with the Anchor programs and makes ledger correctness weaker. |
| Microservices per bounded context | Too much operational load for a solo team. Bounded contexts are Go packages inside one deployable. |
| A custodial model | Would trigger money-transmitter licensing and puts customer funds at risk. |
| solana-bankrun for tests | Deprecated since March 2025. Use LiteSVM, Mollusk and Surfpool instead. |

---

## 3. System boundaries and independence

| Rule | Detail |
|---|---|
| Separate data | payments-core and agent-control each own their database. No cross-database queries. |
| Public coupling only | agent-control talks to payments-core only through the public OpenAPI, with a restricted API key, exactly like a merchant would. |
| Shared payment language | The link between the two products is a standard payment request: Solana Pay (recipient, amount, mint, reference) or x402 `PaymentRequirements`. |
| One-way program call | `tsix_agent_vault` may call `tsix_payments` through `execute_program_pay`, gated by a program-ID allowlist in its config. There is no crate dependency in either direction. `tsix_payments` knows nothing about agents. |
| Shared infra is the indexer | `chain-indexer` is a platform component. It delivers signed events to registered consumers and holds no business logic. |

### Agent pays a TSIX merchant

```mermaid
sequenceDiagram
  participant Agent
  participant PC as payments-core
  participant AC as agent-control
  participant T as Turnkey
  participant SOL as Solana (tsix_agent_vault)
  participant IDX as chain-indexer

  Agent->>PC: POST /v1/payment_intents (merchant creates it, or agent with intents:write)
  PC-->>Agent: payment request {recipient, mint, amount, reference, expires_at}
  Agent->>AC: POST /v1/intents (Ed25519-signed, Idempotency-Key, external_ref = reference)
  AC->>AC: decode, simulate, check policy mirror
  alt under approval threshold
    AC->>T: sign execute_payment (session key)
    T-->>AC: signature (Turnkey policy allows the vault program only)
    AC->>SOL: send
  else needs approval
    AC->>SOL: request_approval -> PendingApproval PDA
    AC-->>Agent: approval_required + approval URL
  end
  SOL-->>IDX: PaymentExecuted event (emit_cpi)
  IDX->>PC: signed event delivery
  IDX->>AC: signed event delivery
  PC->>PC: match by reference, ledger pending -> available at finalized
  PC-->>Agent: webhook / status = succeeded
```

---

## 4. On-chain design (Phase 2 candidates)

These programs are fallbacks behind the build-versus-buy gate (section 0.3). If Swig covers agent limits or Solana Subscriptions covers recurring billing, the matching part below is dropped and replaced with an adapter.

### Programs and accounts

**`tsix_agent_vault`**

| Account | Seeds | Purpose |
|---|---|---|
| Config | `["config"]` | Admin (Squads), guardian (pause only), mint registry with pinned hook program and max fee, max delegation depth (3), max session TTL |
| Vault | `["vault", owner, vault_id]` | Owner, approvers (up to 5), threshold m, pause flag. Its ATAs hold the funds. |
| Agent | `["agent", vault, agent_id]` | Identity key, parent, depth, status, per-tx / rolling-24h (hourly ring) / 30-day / lifetime limits, approval threshold, mint bitmask |
| AllowEntry | `["allow", agent, merchant_owner]` | Merchant allowlist with optional per-merchant cap |
| SessionKey | `["session", agent, session_pubkey]` | Expiry, revoked flag, session cap and spent |
| PendingApproval | `["approval", agent, nonce]` | Payload hash binding destination, mint, amount, reference and memo; approvals bitmap; expiry |

**`tsix_payments`**

| Account | Seeds | Purpose |
|---|---|---|
| PayConfig | `["config"]` | Admin, guardian, mint registry, protocol fee, treasury |
| Merchant | `["merchant", authority]` | Settlement owner, fee override, status |
| PaymentIntent | `["intent", merchant, intent_id]` | Amount, mint, reference, status, expiry. Paid exactly once. |
| Escrow | `["escrow", merchant, escrow_id]` | Payer, amount, release time, arbiter |
| Plan / Subscription | `["plan", merchant, plan_id]`, `["sub", plan, subscriber]` | Recurring billing terms and state |
| SubAuthority | `["sub_auth", subscriber, mint]` | The single token delegate for a subscriber's mint, covering all their subscriptions |
| SubVault | `["sub_vault", subscriber, mint]` | Prefunded subscription balance (default mode, no delegate needed) |

`intent_id` and `escrow_id` are UUIDv7 values generated by payments-core, so every address can be derived off-chain before a transaction is built.

### Key rules

- **Budgets:** amounts are in 6-decimal USD micro-units across the allowlisted stablecoins, assuming a 1:1 peg (documented in an ADR). Budgets are charged at the gross amount. Delegated child agents charge every ancestor's budget.
- **Approvals:** at or above the agent's threshold, `execute_payment` reverts with `ApprovalRequired`. The approval PDA binds the full payload, budgets are re-checked at execution, and the PDA is closed after use, so it cannot be replayed.
- **Token-2022:** each mint's transfer-hook program is pinned in Config; a mint whose hook extension has no program id (USDG on 2026-12-09, [PP-04](../research/pp-04-mints.md)) has no hook. If the hook changes or the fee exceeds `max_fee_bps`, the program fails closed. Net amounts come from token balance deltas.
- **Kill switches:** the guardian can only pause and the admin unpauses. Owner `withdraw` always works, even while paused. This is the non-custodial guarantee.
- **Recurring payments:** an SPL token account can have only one delegate, so there are two modes: a prefunded SubVault (default) or a single SubAuthority delegate per subscriber and mint. `collect_subscription` is permissionless, collects at most one cycle per call, and pays a keeper fee. payments-core runs the default keeper as a River periodic job.
- **Events:** every state change emits an event with `emit_cpi!`, so the indexer reads complete inner-instruction data instead of truncatable logs.
- **Upgrades:** the upgrade authority is a Squads v4 multisig, builds are verifiable, and the IDL is published through the Program Metadata Program.
- **Testing:** LiteSVM for unit and policy-branch tests (with a Token-2022 mint that mirrors USDG), Mollusk for compute-unit benchmarks, proptest for window math, Surfpool for end-to-end runs.

---

## 5. Payments core

**Bounded contexts** (Go packages, one binary): `merchants`, `intents`, `ledger`, `routing`, `ramps`, `subscriptions`, `settlement`, `recon`, `webhooks`, `compliance`.

### Ledger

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

### Routing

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

### x402 (post-MVP epic)

payments-core acts as its own x402 facilitator (`/verify`, `/settle`, `/supported`). Third-party facilitators expect a plain `TransferChecked` from the payer and will likely reject a vault CPI. A TS middleware lets merchants charge agents per API call.

---

## 6. Agent control

### Identity has three layers

1. **On-chain:** an Agent PDA with a session key and limits. The owner can revoke it.
2. **API:** an Ed25519 request key. Each request is signed over method, path, body hash, timestamp and nonce; replays are rejected within a 5-minute nonce window.
3. **Signer:** a Turnkey sub-org per vault and a non-root user per agent. Its policy allows only the vault program plus ComputeBudget.

### Policy source of truth

On-chain PDAs are authoritative. Postgres `policy_mirror` is filled by the indexer and tagged with a slot. It is used for fast pre-checks and responses. If the mirror is stale, agent-control re-reads the account over RPC. The program enforces the rules again regardless.

### Inspection pipeline (runs before every signature)

1. Decode every instruction against known IDLs. Reject any unknown program.
2. Validate the mint against the registry.
3. Pre-check the policy: per-tx limit, window, allowlist, expiry.
4. Simulate and compare token balance deltas with the intended amount.
5. Return a verdict: `allow`, `needs_approval` or `deny`.

### Approvals and audit

- **Approvals:** a PendingApproval PDA is created, and the owner gets an HMAC-signed webhook plus a single-use magic link. The link opens a minimal page served by agent-control that builds the approve transaction for the owner's wallet to sign. SDK and MCP clients poll `GET /approvals/{id}`.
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
    tsix_agent_vault/, tsix_payments/ # Phase 2 candidates, added only if M2 spikes select them
  crates/tsix_common/                 # shared on-chain helpers (placeholder until the first Phase 2 program)
  services/{payments-core/ (Go), agent-control/ (Rust), chain-indexer/ (Rust)}
  apps/{mcp-server/ (TS), landing/ (Astro)}
  sdks/{ts/, python/}
  clients/agent-payments/{js/, rust/}  # Codama output for the capstone program, generated
                                      # (clients/vault/, clients/payments/ follow Phase 2 programs)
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
