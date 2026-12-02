@AGENTS.md

## Claude Code only

- Skills in `.claude/skills/`: `pick-issue`, `new-adr`, `new-migration`, `add-endpoint`, `new-instruction`, `regen-clients`. Use them instead of doing those workflows by hand.
- Hooks in `.claude/hooks/` run automatically:
  - `guard-paths` blocks edits to generated code and to committed migrations.
  - `scan-secrets` blocks writes that contain private keys or live API keys.
  - `commit-msg-guard` blocks commit messages with AI attribution, em dashes, emojis or a non-conventional subject.
  - `deploy-guard` blocks deploys, devnet provisioning and `.keys/` access in any command form.
  - `format-on-edit` formats the edited file when the formatter is installed.
- A blocked hook explains why on stderr. Fix the cause; never work around a hook.
- Path-scoped rules in `.claude/rules/` load when you touch matching files.
