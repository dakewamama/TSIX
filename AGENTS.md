# AGENTS.md

Canonical instructions for every AI coding agent (Claude Code, Codex, Cursor, others) and for humans. `CLAUDE.md` files only import this file. Change rules here, not there.

## Project

TSIX is a B2B service that helps companies adopt stablecoin payments and AI agent payments on Solana. It has two products that work independently and interoperate:

- **TSIX Payments:** payment processing, on/off-ramps, provider routing, subscriptions, settlement and reconciliation, APIs and SDKs.
- **TSIX Agent Controls:** agent registration and identity, budgets, permissions, transaction inspection, approvals, execution, MCP.

An agent can pay a TSIX merchant only through the same public interfaces any other client uses.

## Scope: two phases

1. **Capstone (Phase 1).** Program `tsix_agent_payments`: `register_agent` and `execute_payment` co-signed by owner and agent, one fixed test mint, a receipt per payment ID. Requirements REQ-01 to REQ-18 in `docs/architecture/system-design.md` section 0 are the source of truth. **Where the capstone spec and the platform design disagree, the spec wins.**
2. **Platform (Phase 2).** Everything else in `docs/architecture/system-design.md`. Custom components there are candidates until an M2 evaluation spike and its ADR decide build or buy.

Roadmap: `docs/roadmap.md`. Issues on `dakewamama/TSIX` are titled `<ID>: <title>`, for example `CP-03: IX-01 register_agent`.

## Repo map

| Path | What | Language |
|---|---|---|
| `programs/tsix_agent_payments` | Capstone Anchor program | Rust, Anchor 1.2 |
| `crates/` | Shared Rust libraries (not deployed) | Rust |
| `services/payments-core` | Payments API, ledger, jobs | Go |
| `services/agent-control` | Agent policy, inspection, execution | Rust, Axum |
| `services/chain-indexer` | Chain events to signed deliveries | Rust |
| `apps/mcp-server` | MCP server | TypeScript |
| `apps/landing` | Marketing site | Astro |
| `sdks/ts`, `sdks/python` | Client SDKs and framework adapters | TS, Python |
| `clients/` | Codama-generated program clients (**generated**) | TS, Rust |
| `contracts/` | OpenAPI specs and event JSON Schemas (source of truth for APIs) | YAML, JSON |
| `deploy/` | Docker Compose, Fly.io configs | |
| `docs/` | Architecture, ADRs, roadmap, runbooks | Markdown |
| `tools/scripts/` | Cross-platform Node scripts | JS |

## Commands

Toolchains are pinned in `mise.toml`. Always go through mise tasks.

| Task | Does |
|---|---|
| `mise run setup` | Check the external toolchains (Anchor, Solana), install dependencies, install git hooks (`git config core.hooksPath .claude/hooks/git`). Run `mise install` first for the pinned toolchains |
| `mise run lint` / `mise run fmt` | Lint or format every package |
| `mise run test` | All tests |
| `mise run test:rust` / `test:go` / `test:ts` / `test:python` / `test:scripts` | Tests for one language or for `tools/scripts` |
| `mise run audit:verify` | Verify the Agent Control audit chain for one organization |
| `mise run build:program` / `mise run test:program` | Anchor build / LiteSVM tests |
| `mise run fuzz` | REQ-18 fuzz invariant |
| `mise run e2e:localnet` / `mise run demo` | Program plus CLI end to end on a throwaway validator (no wallet; on Windows run inside WSL) / same, recording `docs/capstone/demo-localnet.md` |
| `mise run gen` / `mise run gen:check` | Regenerate clients from contracts and IDLs / fail on drift |
| `mise run build:clients` | Compile the generated TS clients that apps import |
| `mise run deploy:devnet` / `deploy:localnet` | Human only: provision, build, deploy and record the capstone program |
| `mise run deploy:settlement -- --fee-bps <n>` | Human only: deploy and initialize the `tsix_payments` settlement program (`docs/runbooks/settlement-devnet.md`) |
| `mise run dev` / `mise run dev:down` | Start / stop the local Compose stack |
| `mise run agents:check` | Check that AGENTS.md and CLAUDE.md have not drifted |

## Workflow

1. Start from an issue. Read its acceptance criteria and dependencies (`gh issue view <n>`). Do not start an issue whose dependencies are open without saying so.
2. Branch: `<type>/<ID>-<slug>`, for example `feat/CP-03-register-agent`. Types: `feat`, `fix`, `chore`, `docs`, `refactor`, `test`, `spike`.
3. Contract first: change `contracts/` or the program IDL, run `mise run gen`, then implement.
4. Every change ships tests. Capstone tests are named after the requirement they prove (`req_05_...`).
5. Run `mise run lint` and `mise run test` before opening a PR. Use the PR template and write `Closes #<n>`.
6. If a task is ambiguous, ask before starting. State any assumption that could be wrong in one line.

## Hard rules

**Money**
- Amounts are integer base units: `u64` in Rust, `BIGINT`/`NUMERIC` in SQL, decimal strings in JSON. Never floats.
- An amount always travels with its mint (or asset and network). Never use a currency symbol as an identifier.

**Correctness**
- On-chain state is authoritative. Off-chain copies are mirrors.
- An off-chain approval or ledger entry is not proof of on-chain enforcement.
- Never report a timed-out or unresolved transfer as failed. Never retry an ambiguous payment on another provider until it is reconciled.
- Every mutating endpoint is idempotent (`Idempotency-Key`).

**Generated code**
- Never hand-edit `clients/**`, `**/generated/**`, `**/_generated/**`, `services/payments-core/internal/gen/**` or `target/**`. Change the source and run `mise run gen`.

**Secrets and networks**
- Never read, print or commit `.env*`, keypair files, `id.json` or `~/.config/solana/**`. Never log secrets, private keys or PII.
- Never touch mainnet. Devnet and localnet only.
- Never run deploys (`mise run deploy:*`, `tools/scripts/devnet.mjs`, `tools/scripts/settlement-devnet.mjs`) or read `.keys/`. A human runs them with their own wallet (`docs/runbooks/capstone-devnet.md`).

**Dependencies and design**
- A new dependency, service or external tool needs an ADR (`new-adr` skill) and the user's approval before installing.
- Build-versus-buy gate: before writing a new program, ledger, router or protocol client, check the matching M2 spike. If it has not run, ask.
- Keep the two products independent: no shared database, no calls to each other's private APIs.

**Style and commits**
- Match the existing style of the file. Do not reformat code you are not changing. No comments that explain obvious code.
- Conventional Commits (`feat(payments): ...`). No AI attribution, no `Co-Authored-By` for AI, no em dashes, no emojis.
- Windows-first: no bash or make assumptions. Use mise tasks or `node tools/scripts/*.mjs`.

## Where rules live

| File | Scope |
|---|---|
| `AGENTS.md` (this file) | Repo-wide rules for every agent |
| `<package>/AGENTS.md` | Package-specific rules; read it before editing that package |
| `CLAUDE.md` (any level) | Only `@AGENTS.md`, plus an optional `## Claude Code only` section at the root |
| `.claude/rules/*.md` | Path-scoped detail rules loaded by Claude Code (money, generated code, programs, migrations, contracts) |
| `.claude/settings.json` + `.claude/hooks/` | Enforced permissions and hooks |
| `.claude/skills/` | Repeatable workflows |
| `docs/adr/` | Recorded decisions; a rule that contradicts an Accepted ADR needs a new ADR |
