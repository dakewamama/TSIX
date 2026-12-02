# 0022. AGENTS.md is canonical; CLAUDE.md imports it; hooks enforce rules

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Team
- Roadmap issue: F-03

## Context

Several AI coding tools work in this repo. Claude Code reads CLAUDE.md (and reads AGENTS.md only when no CLAUDE.md exists); Codex and others read AGENTS.md. Maintaining rules in two places causes drift, and written rules alone do not stop mistakes.

## Decision

- Root `AGENTS.md` holds architecture pointers, commands and rules. Each package has a short `AGENTS.md`.
- Every `CLAUDE.md` contains `@AGENTS.md` plus, at most, a Claude-only section. A CI check enforces this.
- Path-scoped `.claude/rules/` cover money, generated code, Solana programs and migrations.
- `.claude/settings.json` allows routine commands (`mise run *`, tests, linters), asks for pushes and deploys, and denies reading secrets, editing generated code, force pushes and mainnet commands.
- Node hooks (cross-platform) block edits to generated paths and applied migrations, scan for secrets, format edited files and reject commit messages with AI attribution, em dashes or emojis.
- Project skills: pick-issue, new-adr, new-migration, add-endpoint, new-instruction, regen-clients.

## Alternatives considered

- Separate CLAUDE.md and AGENTS.md content: drifts.
- Rules without hooks: relies on every agent following instructions perfectly.

## Consequences

- Humans and agents share one rule set.
- Hooks must run on Windows, so they are Node scripts.

## References

- docs/architecture/system-design.md section 9
