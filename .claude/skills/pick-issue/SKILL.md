---
name: pick-issue
description: Start work on a roadmap issue by ID or number. Reads the issue, checks dependencies, creates the branch and plans against the acceptance criteria. Use when asked to work on an issue such as "CP-03" or "#12".
---

# Pick an issue

1. **Find it.** By number: `gh issue view <n> --repo dakewamama/TSIX`. By roadmap ID: `gh issue list --repo dakewamama/TSIX --state all --search "<ID>: in:title"`.
2. **Check dependencies.** The body lists them under "Dependencies". For each, check its state. If any is open, tell the user which, and ask before continuing.
3. **Check the gate.** If the issue builds a program, ledger, router or protocol client, confirm the matching M2 spike and ADR exist. If not, stop and ask.
4. **Branch.** From an up-to-date `main`: `git switch -c <type>/<ID>-<slug>` (types: feat, fix, chore, docs, refactor, test, spike).
5. **Read the rules.** Root `AGENTS.md`, the package `AGENTS.md`, and the matching `.claude/rules/*.md`.
6. **Plan.** Write a short plan that maps each acceptance criterion to a change and a test. Share it before large changes.
7. **Implement** with the matching skill (`add-endpoint`, `new-instruction`, `new-migration`, `new-adr`).
8. **Verify.** `mise run lint` and `mise run test` pass; every acceptance criterion is checked.
9. **PR.** Use `.github/pull_request_template.md`, title `<type>(<scope>): <summary> (<ID>)`, body includes `Closes #<n>`. Ask before pushing.
