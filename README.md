# TSIX

TSIX is a B2B service for companies moving their payments into web3. We provide two products on Solana that work on their own and together. **TSIX Payments** handles stablecoin payment processing, on-ramps and off-ramps, provider routing, subscriptions, settlement and reconciliation through APIs and SDKs. **TSIX Agent Controls** gives AI agents a verifiable identity, budgets, permissions, transaction inspection, approvals and execution, including an MCP server. An agent can pay a TSIX merchant through the same public interfaces any other client uses.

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
| Rust | 1.92+ |
| Anchor CLI | 1.2.x |
| Solana CLI (Agave) | 3.1.x |
| Go | 1.25 |
| Node / pnpm | 22 / 10 |
| Python / uv | 3.12 / 0.10 |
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
