# 0003. mise for toolchains and tasks

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Team
- Roadmap issue: F-02

## Context

Development happens on Windows and Linux CI. `make` is not available on the Windows machines, bash cannot be assumed, and the repo needs pinned versions of Rust, Go, Node, pnpm, Python, uv, Solana (Agave) and Anchor.

## Decision

Use mise (`mise.toml` at the root) to pin every toolchain and to define tasks (`setup`, `lint`, `test`, `gen`, `gen:check`, `dev`, `db:migrate`, `test:program`, `fuzz`). Tasks call only cross-platform binaries (`cargo`, `go`, `pnpm`, `uv`, `anchor`, `docker`) or `node tools/scripts/*.mjs`. `run_windows` is used only when unavoidable.

Where mise cannot install a tool cleanly on Windows (the Agave installer needs admin rights), the documented fallback is the official release archive placed on the user PATH, with the version still checked by a mise task.

## Alternatives considered

- Make or just: `make` is missing on Windows; `just` adds a second tool for tasks while versions still need pinning elsewhere.
- Turborepo: JavaScript-centric; does not pin Rust, Go or Solana toolchains.
- asdf: no native Windows support.
- Per-language version files only: no single entry point for tasks.

## Consequences

- `mise run <task>` is the one command surface for humans, agents and CI.
- Agents are allowed to run `mise run *` without prompts (ADR 0022).
- Task scripts must be tested on Windows and Ubuntu.

## References

- docs/architecture/system-design.md sections 2 and 10
- ADR 0009
