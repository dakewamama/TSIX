# 0002. Polyglot monorepo layout

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Team
- Roadmap issue: F-01

## Context

TSIX spans Anchor programs (Rust), payments-core (Go), agent-control and chain-indexer (Rust), an MCP server, SDKs and a landing page (TypeScript), and a Python SDK. Contracts (OpenAPI, event schemas, Anchor IDL) feed generated clients in several languages, so a change in one place must be checked against all consumers in the same change.

## Decision

One repository with native workspaces per language: a Cargo workspace (programs, crates, Rust services), `go.work`, a pnpm workspace and a uv workspace. Top-level folders: `programs/`, `crates/`, `services/`, `apps/`, `sdks/`, `clients/` (generated), `contracts/`, `deploy/`, `docs/`, `tools/`, `tests/e2e/`. Ownership per path is declared in CODEOWNERS.

## Alternatives considered

- One repository per service: contract changes need coordinated multi-repo PRs; generated clients drift.
- A single-language stack (TypeScript everywhere): loses compile-time type sharing with the Anchor programs and is weaker for ledger correctness (see ADR 0011, 0012).
- Nx or Bazel for orchestration: heavy for a team of three; native workspaces plus mise tasks are enough.

## Consequences

- One PR can change a contract, regenerate clients and update every consumer, with CI checking all of it.
- CI must use path filters so unrelated jobs do not run.
- Contributors need several toolchains; mise pins them (ADR 0003).

## References

- docs/architecture/system-design.md sections 2 and 8
