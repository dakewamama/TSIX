# TSIX Roadmap

Generated from the roadmap source on 2026-12-02. GitHub is the live tracker: [issues](https://github.com/dakewamama/TSIX/issues), [milestones](https://github.com/dakewamama/TSIX/milestones). Each issue carries its context, acceptance criteria, dependencies and references.

## How to use this roadmap

- Pick an unblocked issue in the current milestone; its dependencies must be closed first.
- Branch as `<type>/<ID>-<slug>` (for example `feat/CP-03-register-agent`) and close the issue from the PR with `Closes #<number>`.
- M1 is the capstone and follows the team specification (REQ-01 to REQ-18). M2 decides which Phase 2 components are built and which are adopted. M3 and M4 issues marked "per RS-xx decision" wait for that spike.

## Labels

| Group | Labels |
|---|---|
| area | `area:onchain`, `area:payments`, `area:agents`, `area:indexer`, `area:mcp`, `area:sdk`, `area:contracts`, `area:landing`, `area:infra`, `area:devex`, `area:docs`, `area:research` |
| type | `type:epic`, `type:feature`, `type:chore`, `type:spike`, `type:security` |
| priority | `priority:p0`, `priority:p1`, `priority:p2` |
| phase | `phase:capstone`, `phase:platform` |
| owner | `owner:dake`, `owner:alex`, `owner:jeremy` |

## Milestone order

```mermaid
flowchart LR
  M0[M0 Foundation] --> M1[M1 Capstone program]
  M1 --> M2[M2 Research and selection gate]
  M0 --> M3[M3 Payments platform]
  M2 --> M3
  M2 --> M4[M4 Agent controls platform]
  M3 --> M5[M5 Agent payments, MCP, SDKs]
  M4 --> M5
  M5 --> M6[M6 Launch]
  M6 --> M7[M7 Post-MVP]
```

Service skeletons in M3 and M4 (PC-01 to PC-05, AC-01, IX-01) only depend on M0 and can start in parallel with the capstone.

## M0 Foundation and guardrails

Monorepo, toolchains, agent guardrails, ADRs, CI, contracts skeleton. Epic: [#1](https://github.com/dakewamama/TSIX/issues/1)

| Issue | ID | Title | Owner | Priority | Depends on |
|---|---|---|---|---|---|
| [#9](https://github.com/dakewamama/TSIX/issues/9) | F-01 | Monorepo skeleton with Cargo, Go, pnpm and uv workspaces | team | p0 | - |
| [#10](https://github.com/dakewamama/TSIX/issues/10) | F-02 | mise toolchain pins and core tasks | team | p0 | F-01 |
| [#11](https://github.com/dakewamama/TSIX/issues/11) | F-03 | AGENTS.md hierarchy, CLAUDE.md imports and path-scoped rules | team | p0 | F-01 |
| [#12](https://github.com/dakewamama/TSIX/issues/12) | F-04 | Claude Code settings, permissions and hooks | team | p0 | F-03 |
| [#13](https://github.com/dakewamama/TSIX/issues/13) | F-05 | Project skills for repeatable workflows | team | p1 | F-03 |
| [#14](https://github.com/dakewamama/TSIX/issues/14) | F-06 | Foundation ADRs | team | p0 | F-01 |
| [#15](https://github.com/dakewamama/TSIX/issues/15) | F-07 | Docker Compose local stack | team | p1 | F-02 |
| [#16](https://github.com/dakewamama/TSIX/issues/16) | F-08 | Contracts directory and gen / gen:check pipeline | team | p1 | F-02 |
| [#17](https://github.com/dakewamama/TSIX/issues/17) | F-09 | GitHub Actions CI with path filters | team | p0 | F-02 |
| [#18](https://github.com/dakewamama/TSIX/issues/18) | F-10 | Security baseline in CI | team | p1 | F-09 |
| [#19](https://github.com/dakewamama/TSIX/issues/19) | F-11 | Shared service contract schemas v1 | team | p1 | F-08 |
| [#20](https://github.com/dakewamama/TSIX/issues/20) | F-12 | Release automation with release-please | team | p2 | F-09 |
| [#21](https://github.com/dakewamama/TSIX/issues/21) | F-13 | Upgrade local toolchain to Anchor 1.2 and Solana 3.1 | team | p0 | - |

## M1 Capstone program

tsix_agent_payments per spec REQ-01 to REQ-18: register agent, co-signed payment, receipt. Epic: [#2](https://github.com/dakewamama/TSIX/issues/2)

| Issue | ID | Title | Owner | Priority | Depends on |
|---|---|---|---|---|---|
| [#22](https://github.com/dakewamama/TSIX/issues/22) | CP-01 | Anchor workspace for tsix_agent_payments with a build-time test mint | jeremy | p0 | F-13 |
| [#23](https://github.com/dakewamama/TSIX/issues/23) | CP-02 | LiteSVM test fixture shared by all requirement tests | jeremy | p0 | CP-01 |
| [#24](https://github.com/dakewamama/TSIX/issues/24) | CP-03 | IX-01 register_agent | jeremy | p0 | CP-02 |
| [#25](https://github.com/dakewamama/TSIX/issues/25) | CP-04 | IX-02 signer, registration, mint and ownership validation | alex | p0 | CP-03 |
| [#26](https://github.com/dakewamama/TSIX/issues/26) | CP-05 | IX-02 amount, expiry, balance and replay refusals | alex | p0 | CP-04 |
| [#27](https://github.com/dakewamama/TSIX/issues/27) | CP-06 | IX-02 transfer and receipt in one transaction | jeremy | p0 | CP-05 |
| [#28](https://github.com/dakewamama/TSIX/issues/28) | CP-07 | REQ-18 fuzz invariant: no receipt without its transfer | jeremy | p0 | CP-06 |
| [#29](https://github.com/dakewamama/TSIX/issues/29) | CP-08 | Codama clients for tsix_agent_payments | alex | p0 | CP-06 |
| [#30](https://github.com/dakewamama/TSIX/issues/30) | CP-09 | Off-chain client: preview, co-sign and verify | alex | p0 | CP-08 |
| [#31](https://github.com/dakewamama/TSIX/issues/31) | CP-10 | Devnet provisioning and deploy | jeremy | p0 | CP-06 |
| [#32](https://github.com/dakewamama/TSIX/issues/32) | CP-11 | Capstone evidence, traceability matrix and demo | dake | p0 | CP-07, CP-09, CP-10 |

## M2 Research and selection gate

Evaluate existing infrastructure before building custom components. Each spike ends in an ADR. Epic: [#3](https://github.com/dakewamama/TSIX/issues/3)

| Issue | ID | Title | Owner | Priority | Depends on |
|---|---|---|---|---|---|
| [#33](https://github.com/dakewamama/TSIX/issues/33) | RS-01 | Spike: Swig for agent spending limits and revocation | jeremy | p1 | CP-11 |
| [#34](https://github.com/dakewamama/TSIX/issues/34) | RS-02 | Spike: Solana Subscriptions for recurring payments | jeremy | p1 | CP-11 |
| [#35](https://github.com/dakewamama/TSIX/issues/35) | RS-03 | Spike: Payment Channels v1 for metered sessions | jeremy | p2 | CP-11 |
| [#36](https://github.com/dakewamama/TSIX/issues/36) | RS-04 | Spike: Pay Kit and Pay CLI (x402, MPP, AP2, MCP payments) | alex | p1 | CP-11 |
| [#37](https://github.com/dakewamama/TSIX/issues/37) | RS-05 | Spike: Kora for fee payment | jeremy | p2 | CP-11 |
| [#38](https://github.com/dakewamama/TSIX/issues/38) | RS-06 | Spike: Hyperswitch routing and connectors | dake | p1 | CP-11 |
| [#39](https://github.com/dakewamama/TSIX/issues/39) | RS-07 | Spike: Formance ledger and reconciliation | dake | p1 | CP-11 |
| [#40](https://github.com/dakewamama/TSIX/issues/40) | RS-08 | Experiment 1: direct payment baseline | dake | p1 | CP-11 |
| [#41](https://github.com/dakewamama/TSIX/issues/41) | RS-09 | Experiment 2: delegated payment | alex | p1 | RS-01 |
| [#42](https://github.com/dakewamama/TSIX/issues/42) | RS-10 | Experiment 3: shared exposure across a payment and a session | jeremy | p1 | RS-01, RS-03 |
| [#43](https://github.com/dakewamama/TSIX/issues/43) | RS-11 | Experiment 4: reconciliation of duplicate and ambiguous results | dake | p1 | RS-07 |
| [#44](https://github.com/dakewamama/TSIX/issues/44) | RS-12 | Consolidated platform architecture decision | team | p1 | RS-01, RS-02, RS-04, RS-06, RS-07 |

## M3 Payments platform

payments-core: intents, ledger, routing, ramps, subscriptions, settlement and reconciliation. Epic: [#4](https://github.com/dakewamama/TSIX/issues/4)

| Issue | ID | Title | Owner | Priority | Depends on |
|---|---|---|---|---|---|
| [#45](https://github.com/dakewamama/TSIX/issues/45) | PC-01 | payments-core service skeleton (Go, chi, slog, health) | dake | p1 | F-07 |
| [#46](https://github.com/dakewamama/TSIX/issues/46) | PC-02 | Migrations and sqlc setup | dake | p1 | PC-01 |
| [#47](https://github.com/dakewamama/TSIX/issues/47) | PC-03 | payments.v1 OpenAPI spec and strict server | dake | p1 | F-08, F-11, PC-01 |
| [#48](https://github.com/dakewamama/TSIX/issues/48) | PC-04 | Merchants, API keys and scopes | dake | p1 | PC-03 |
| [#49](https://github.com/dakewamama/TSIX/issues/49) | PC-05 | Idempotency-Key middleware | dake | p1 | PC-04 |
| [#50](https://github.com/dakewamama/TSIX/issues/50) | PC-06 | Ledger per RS-07 decision | dake | p1 | PC-02, RS-07 |
| [#51](https://github.com/dakewamama/TSIX/issues/51) | PC-07 | River jobs and transactional outbox | dake | p1 | PC-02 |
| [#52](https://github.com/dakewamama/TSIX/issues/52) | PC-08 | Signer abstraction with Turnkey and local keypair | dake | p1 | PC-01 |
| [#53](https://github.com/dakewamama/TSIX/issues/53) | PC-09 | Payment intents with the direct route | dake | p1 | PC-05, PC-06, PP-01 |
| [#54](https://github.com/dakewamama/TSIX/issues/54) | PC-10 | Chain event ingest with commitment handling | dake | p1 | PC-07, IX-02 |
| [#55](https://github.com/dakewamama/TSIX/issues/55) | PC-11 | USDT and USDG (Token-2022) support | dake | p1 | PC-09, PP-04 |
| [#56](https://github.com/dakewamama/TSIX/issues/56) | PC-12 | Outbound merchant webhooks (Standard Webhooks) | dake | p1 | PC-07 |
| [#57](https://github.com/dakewamama/TSIX/issues/57) | PC-13 | Routing per RS-06 decision | dake | p1 | PC-09, RS-06 |
| [#58](https://github.com/dakewamama/TSIX/issues/58) | PC-14 | Circle Mint ramp adapter (sandbox) | dake | p1 | PC-13 |
| [#59](https://github.com/dakewamama/TSIX/issues/59) | PC-15 | Refunds | dake | p2 | PC-09, PC-08 |
| [#60](https://github.com/dakewamama/TSIX/issues/60) | PC-16 | Reconciliation and exception queue | dake | p1 | PC-10, PC-14, RS-11 |
| [#61](https://github.com/dakewamama/TSIX/issues/61) | PC-17 | Subscriptions per RS-02 decision | dake | p1 | PC-07, RS-02 |
| [#62](https://github.com/dakewamama/TSIX/issues/62) | PC-18 | Compliance hooks (screening, KYB, travel rule) | dake | p2 | PC-09 |
| [#63](https://github.com/dakewamama/TSIX/issues/63) | PC-19 | Rate limiting and OpenTelemetry | dake | p1 | PC-04 |
| [#64](https://github.com/dakewamama/TSIX/issues/64) | PP-01 | Decide and implement on-chain payment intents | jeremy | p1 | RS-08 |
| [#65](https://github.com/dakewamama/TSIX/issues/65) | PP-02 | Escrow (if needed after M2) | jeremy | p2 | PP-01 |
| [#66](https://github.com/dakewamama/TSIX/issues/66) | PP-03 | On-chain recurring payments per RS-02 decision | jeremy | p1 | RS-02 |
| [#67](https://github.com/dakewamama/TSIX/issues/67) | PP-04 | Verify USDT and USDG mints and set up devnet mirror mints | jeremy | p1 | CP-10 |

## M4 Agent controls platform

agent-control, chain-indexer and on-chain spending enforcement. Epic: [#5](https://github.com/dakewamama/TSIX/issues/5)

| Issue | ID | Title | Owner | Priority | Depends on |
|---|---|---|---|---|---|
| [#68](https://github.com/dakewamama/TSIX/issues/68) | IX-01 | chain-indexer skeleton with Helius webhooks and event decoding | alex | p1 | F-07, CP-08 |
| [#69](https://github.com/dakewamama/TSIX/issues/69) | IX-02 | Consumer registry and signed event delivery | alex | p1 | IX-01 |
| [#70](https://github.com/dakewamama/TSIX/issues/70) | IX-03 | Indexer backfill | alex | p2 | IX-02 |
| [#71](https://github.com/dakewamama/TSIX/issues/71) | AC-01 | agent-control skeleton (Axum, sqlx, utoipa) | alex | p1 | F-07 |
| [#72](https://github.com/dakewamama/TSIX/issues/72) | AC-02 | Organizations, agents and Ed25519 request auth | alex | p1 | AC-01, CP-08 |
| [#73](https://github.com/dakewamama/TSIX/issues/73) | AC-03 | On-chain spending enforcement per RS-01 decision | jeremy | p1 | RS-01, AC-02 |
| [#74](https://github.com/dakewamama/TSIX/issues/74) | AC-04 | Policy mirror with RPC fallback | alex | p1 | AC-03, IX-02 |
| [#75](https://github.com/dakewamama/TSIX/issues/75) | AC-05 | Transaction inspection pipeline | alex | p1 | AC-04 |
| [#76](https://github.com/dakewamama/TSIX/issues/76) | AC-06 | Turnkey signer with sub-org per organization | alex | p1 | AC-02 |
| [#77](https://github.com/dakewamama/TSIX/issues/77) | AC-07 | Execution with idempotency and receipts | alex | p1 | AC-05, AC-06 |
| [#78](https://github.com/dakewamama/TSIX/issues/78) | AC-08 | Approval mechanism bound to exact payment terms | alex | p1 | AC-07 |
| [#79](https://github.com/dakewamama/TSIX/issues/79) | AC-09 | Delegated authority and revocation | jeremy | p1 | AC-03 |
| [#80](https://github.com/dakewamama/TSIX/issues/80) | AC-10 | Hash-chained audit log | alex | p1 | AC-02 |

## M5 Agent payments, MCP and SDKs

Agents paying through TSIX Payments; MCP server; SDKs and framework adapters. Epic: [#6](https://github.com/dakewamama/TSIX/issues/6)

| Issue | ID | Title | Owner | Priority | Depends on |
|---|---|---|---|---|---|
| [#81](https://github.com/dakewamama/TSIX/issues/81) | AP-01 | End-to-end: agent pays a TSIX merchant | team | p1 | PC-10, AC-07 |
| [#82](https://github.com/dakewamama/TSIX/issues/82) | AP-02 | TypeScript SDK | alex | p1 | PC-03, AC-01 |
| [#83](https://github.com/dakewamama/TSIX/issues/83) | AP-03 | Python SDK | alex | p1 | PC-03, AC-01 |
| [#84](https://github.com/dakewamama/TSIX/issues/84) | AP-04 | MCP server over stdio with read-only tools | alex | p1 | AP-02, RS-04 |
| [#85](https://github.com/dakewamama/TSIX/issues/85) | AP-05 | MCP Streamable HTTP with OAuth | alex | p1 | AP-04 |
| [#86](https://github.com/dakewamama/TSIX/issues/86) | AP-06 | MCP pay tool with approval handoff | alex | p1 | AP-05, AC-08 |
| [#87](https://github.com/dakewamama/TSIX/issues/87) | AP-07 | Vercel AI SDK adapter and example agent | alex | p2 | AP-02 |
| [#88](https://github.com/dakewamama/TSIX/issues/88) | AP-08 | OpenAI Agents SDK adapter (Python) and example | alex | p2 | AP-03 |
| [#89](https://github.com/dakewamama/TSIX/issues/89) | AP-09 | Reference merchant app and checkout plugin | dake | p1 | AP-02, PC-12 |
| [#90](https://github.com/dakewamama/TSIX/issues/90) | AP-10 | SDK and MCP release pipeline | team | p2 | AP-02, AP-03, F-12 |

## M6 Launch

Deploy, runbooks, landing page, API docs and demo. Epic: [#7](https://github.com/dakewamama/TSIX/issues/7)

| Issue | ID | Title | Owner | Priority | Depends on |
|---|---|---|---|---|---|
| [#91](https://github.com/dakewamama/TSIX/issues/91) | L-01 | Fly.io deploy for services | team | p1 | PC-19, AC-10, IX-03 |
| [#92](https://github.com/dakewamama/TSIX/issues/92) | L-02 | Secrets management and runbooks | team | p1 | L-01 |
| [#93](https://github.com/dakewamama/TSIX/issues/93) | L-03 | Landing page scaffold (Astro, static) | team | p1 | F-02 |
| [#94](https://github.com/dakewamama/TSIX/issues/94) | L-04 | Landing page content and design | team | p1 | L-03 |
| [#95](https://github.com/dakewamama/TSIX/issues/95) | L-05 | Landing page deploy | team | p1 | L-04 |
| [#96](https://github.com/dakewamama/TSIX/issues/96) | L-06 | Platform demo of flows A, B and C | team | p1 | AP-01, AP-06, AP-09 |
| [#97](https://github.com/dakewamama/TSIX/issues/97) | L-07 | Public API reference | team | p2 | PC-03, AC-01 |

## M7 Post-MVP backlog

Work after the MVP, including mainnet readiness. Epic: [#8](https://github.com/dakewamama/TSIX/issues/8)

| Issue | ID | Title | Owner | Priority | Depends on |
|---|---|---|---|---|---|
| [#98](https://github.com/dakewamama/TSIX/issues/98) | X-01 | x402 facilitator and merchant middleware | team | p2 | RS-04 |
| [#99](https://github.com/dakewamama/TSIX/issues/99) | X-02 | Metered sessions (spec Flow D) | team | p2 | RS-03, RS-10 |
| [#100](https://github.com/dakewamama/TSIX/issues/100) | X-03 | Yellowstone gRPC ingest | team | p2 | IX-02 |
| [#101](https://github.com/dakewamama/TSIX/issues/101) | X-04 | Second ramp provider adapter | team | p2 | PC-14 |
| [#102](https://github.com/dakewamama/TSIX/issues/102) | X-05 | LangChain adapter | team | p2 | AP-03 |
| [#103](https://github.com/dakewamama/TSIX/issues/103) | X-06 | Stablecoin depeg circuit breaker | team | p2 | AC-03 |
| [#104](https://github.com/dakewamama/TSIX/issues/104) | X-07 | Mainnet readiness | team | p2 | L-02 |
| [#105](https://github.com/dakewamama/TSIX/issues/105) | X-08 | Merchant dashboard | team | p2 | L-06 |
