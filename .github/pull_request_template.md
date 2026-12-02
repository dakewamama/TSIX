## Summary

<!-- What changed and why, in two or three sentences. -->

Closes #<!-- issue number --> (<!-- roadmap ID, e.g. CP-03 -->)

## Acceptance criteria

<!-- Copy the checklist from the issue and tick what this PR satisfies. -->

- [ ]

## Requirement traceability (capstone program changes only)

| REQ | Test | Instruction |
|---|---|---|
| | | |

## Checklist

- [ ] Tests added or updated, and `mise run test` passes
- [ ] `mise run lint` passes
- [ ] Contracts or IDL changed first, and `mise run gen` output is committed (`mise run gen:check` clean)
- [ ] New dependency, service or changed decision has an ADR in `docs/adr/`
- [ ] Amounts are integer base units with a mint or asset attached
- [ ] No secrets, keypairs or `.env` content; nothing touches mainnet
- [ ] Docs updated where behavior or a documented decision changed
- [ ] Conventional Commit messages, no AI attribution, no em dashes, no emojis
