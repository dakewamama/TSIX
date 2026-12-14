# TSIX

TSIX is a B2B service for companies moving their payments into web3. We provide two products on Solana that work on their own and together. **TSIX Payments** handles stablecoin payment processing, on-ramps and off-ramps, provider routing, subscriptions, settlement and reconciliation through APIs and SDKs. **TSIX Agent Controls** gives AI agents a verifiable identity, budgets, permissions, transaction inspection, approvals and execution, including an MCP server. An agent can pay a TSIX merchant through the same public interfaces any other client uses.

## Capstone: payments that an owner and an AI agent co-sign

**Problem.** A company wants an AI agent to pay for services, but an agent holding a wallet is an unbounded spending authority. The merchant needs proof that a human owner approved the exact amount, mint, destination and payment ID, not just that a backend said so.

**Solution.** `tsix_agent_payments` is an Anchor program on Solana devnet. The owner registers the agent once. Every payment is co-signed by the owner and the agent and carries a unique 16-byte payment ID. The program checks the signed terms, transfers one fixed test stablecoin with `transfer_checked`, and creates a receipt PDA in the same instruction. If the transfer fails, the receipt rolls back with it. Anyone can read the receipt to confirm what was authorized and paid.

| Item | Value |
|---|---|
| Network | Solana devnet |
| Program ID | [`8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN`](https://explorer.solana.com/address/8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN?cluster=devnet) |
| Test mint (6 decimals) | [`7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3`](https://explorer.solana.com/address/7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3?cluster=devnet) |
| Stack | Anchor 1.2, Agave 3.1/4.5, LiteSVM, `@solana/kit`, Codama |
| Requirement coverage | REQ-01 to REQ-18, [traceability matrix](docs/capstone/traceability.md) |
| Test suite | 20 requirement tests, the REQ-18 seeded fuzz, 2 smoke tests |
| Devnet deployment | [program, mint, accounts and smoke payment](docs/capstone/devnet.md) |
| Devnet test run | [requirement checks against the deployed program](docs/capstone/devnet-tests.md) |

### Architecture

```mermaid
flowchart LR
  O[Owner wallet] -->|IX-01 register_agent| P[tsix_agent_payments]
  O -->|IX-02 co-sign| P
  A[Agent wallet] -->|IX-02 co-sign| P
  CLI[apps/capstone-cli] -->|preview and verify| O
  CLI -->|preview and verify| A
  P -->|create| R[(AgentRegistration PDA)]
  P -->|create| X[(PaymentReceipt PDA)]
  P -->|TransferChecked| T[SPL Token test mint]
  T -->|amount| M[Merchant token account]
```

```mermaid
sequenceDiagram
  participant Owner
  participant Agent
  participant CLI as capstone-cli
  participant Program as tsix_agent_payments
  participant Token as SPL Token
  Owner->>Program: register_agent(agent)
  Agent->>CLI: request a payment
  CLI->>CLI: decode the message and preview the exact terms
  Owner->>CLI: approve and sign
  Agent->>CLI: co-sign the same message
  CLI->>Program: execute_payment(payment_id, merchant, amount, expires_at)
  Program->>Program: verify registration, mint, owners, expiry, balance and unused ID
  Program->>Token: transfer_checked(amount)
  Program->>Program: create PaymentReceipt
  CLI->>Program: read the receipt and compare token balances
  Program-->>CLI: receipt matches the previewed terms
```

### Program specification

| Instruction | Signers | Accounts | Rules |
|---|---|---|---|
| IX-01 `register_agent(agent)` | Owner | Creates `AgentRegistration` PDA `["agent", owner, agent]` | Rejects the owner as its own agent and a duplicate registration |
| IX-02 `execute_payment(payment_id, merchant, amount, expires_at)` | Owner and agent | Creates `PaymentReceipt` PDA `["receipt", owner, payment_id]` | Requires a registered owner and agent, amount above zero, an unexpired term, the fixed test mint, a source owned by the owner, a destination owned by the merchant, no self-payment, sufficient balance and an unused payment ID |

The program has no update or close instruction for either PDA. Off-chain records cannot change a receipt.

| Refusal | Error |
|---|---|
| Owner tries to register itself | `OwnerCannotBeAgent` |
| Registration already exists | `AgentAlreadyRegistered` |
| Agent is not registered for this owner | `AgentNotRegistered` |
| Amount is zero | `ZeroAmount` |
| Payment is at or past expiry | `PaymentExpired` |
| Payment ID was already used | `PaymentAlreadyCompleted` |
| Mint or token account is not the test mint | `UnsupportedMint` |
| Source is not owned by the owner | `WrongSourceOwner` |
| Destination is not owned by the merchant | `WrongDestinationOwner` |
| Owner is also the merchant | `SelfPayment` |
| Source balance is below the amount | `InsufficientSourceBalance` |

**Invariant (REQ-18).** A receipt exists only when its matching transfer moved the exact amount from the recorded source to the recorded destination. A seeded sequence fuzz test drives registrations, payments, replays, invalid terms and transfers the token program refuses, then checks every receipt and every balance.

### Tests

The screenshot is the real output of the LiteSVM requirement suite, fuzz invariant and smoke tests:

![Passing capstone test suite](docs/capstone/tests-local.png)

```sh
mise run test:program    # 20 requirement tests, REQ-18 fuzz, smoke tests
mise run fuzz            # REQ-18 at depth: 64 seeds, 400 steps
mise run test:devnet     # human only: the same checks against devnet, with your wallet
mise run demo            # program and CLI end to end on a throwaway local validator
```

`mise run demo` loads the SBPF V3 build on a local validator, so it needs Agave 4.5 first on `PATH` (ADR 0051). `mise run test:devnet` only signs transactions against the deployed program and works with the pinned 3.1 CLI.

| Evidence | What it proves |
|---|---|
| [`docs/capstone/traceability.md`](docs/capstone/traceability.md) | Every REQ maps to its instruction, named error and test |
| [`docs/capstone/devnet-tests.md`](docs/capstone/devnet-tests.md) | Register, pay, replay refusal and every CLI-reachable refusal on the deployed devnet program |
| [`docs/capstone/devnet.md`](docs/capstone/devnet.md) | Program ID, test mint, token accounts and the devnet smoke payment |
| [`docs/capstone/demo-localnet.md`](docs/capstone/demo-localnet.md) | The CLI flow, signed previews, receipt verification and no token movement on refusal |

REQ-01, REQ-05 and REQ-06 are missing-signature checks. LiteSVM proves them directly because a signed devnet transaction cannot omit a required signature. REQ-04 is covered in both places.

### Quickstart for the capstone

```sh
mise install              # toolchains pinned in mise.toml
mise run setup            # dependencies and git hooks
mise run test:program     # build the program and run the LiteSVM suite
mise run demo             # local validator, CLI end to end, recorded evidence
```

## Team

| Member | Area |
|---|---|
| Dake | Payment providers, orchestration, settlement, reconciliation |
| Alex | Agent identity, policy enforcement, approval, MCP |
| Jeremy | On-chain protocol comparison, delegated authority, interoperability |

## Capstone and platform

| Phase | Scope |
|---|---|
| **Phase 1: Capstone** | Program `tsix_agent_payments`. An owner registers an agent; owner and agent co-sign the exact payment; the program transfers a fixed test stablecoin and records a receipt under a unique payment ID. Requirements REQ-01 to REQ-18. |
| **Phase 2: Platform** | The full business, built only after the build-versus-buy evaluation (Swig, Solana Subscriptions, Payment Channels, Pay Kit, Kora, Hyperswitch, Formance) decides what to reuse. |

## Quickstart

Prerequisites (pinned in `mise.toml`):

| Tool | Version |
|---|---|
| mise | 2026.12 or newer |
| Rust | 1.89 |
| Anchor CLI | 1.2.x |
| Solana CLI (Agave) | 3.1.x |
| Go | 1.25 |
| Node / pnpm | 22 / 10 |
| Python / uv | 3.11 / 0.10 |
| Docker | any recent |

On Windows, the Agave installer needs administrator rights. Without them, extract the official `solana-release-x86_64-pc-windows-msvc.tar.bz2` and put its `bin` folder first on your user PATH.

```sh
mise install          # toolchains
mise run setup        # dependencies and git hooks
mise run dev          # local stack (Postgres, test validator, services)
mise run test         # all tests
mise run test:program # capstone program tests
```

## Repository map

| Path | Contents |
|---|---|
| `programs/tsix_agent_payments` | Capstone Anchor program |
| `apps/capstone-cli` | Preview, co-sign and verify client |
| `crates/` | Shared Rust libraries |
| `services/payments-core` | Payments API, ledger, jobs (Go) |
| `services/agent-control` | Agent policy, inspection, execution (Rust) |
| `services/chain-indexer` | Chain events to signed deliveries (Rust) |
| `apps/mcp-server` | MCP server (TypeScript) |
| `apps/landing` | Landing page (Astro) |
| `sdks/ts`, `sdks/python` | Client SDKs and framework adapters |
| `clients/` | Generated program clients (do not edit) |
| `contracts/` | OpenAPI specs and event schemas |
| `deploy/` | Docker Compose and Fly.io configuration |
| `docs/` | Architecture, ADRs, roadmap, runbooks, research |

## Documentation

- [Public API reference](docs/api-reference.md)
- [System design](docs/architecture/system-design.md)
- [Roadmap](docs/roadmap.md)
- [Architecture Decision Records](docs/adr/README.md)
- [Agent and contributor rules](AGENTS.md)

## Contributing

1. Pick an issue. Issues are titled `<ID>: <title>` (for example `CP-03: IX-01 register_agent`) and list their dependencies and acceptance criteria.
2. Branch as `<type>/<ID>-<slug>`, for example `feat/CP-03-register-agent`.
3. Change contracts first, run `mise run gen`, then implement with tests.
4. Run `mise run lint` and `mise run test`, then open a PR with `Closes #<number>`.
5. Commit with Conventional Commits, for example `feat(onchain): add register_agent`. No AI attribution, em dashes or emojis.
6. Adding a dependency or service needs an ADR (`docs/adr/`).

AI coding agents follow the same rules through [AGENTS.md](AGENTS.md).
