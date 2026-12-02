---
name: new-adr
description: Create a new Architecture Decision Record in docs/adr with the next number. Use when adding a dependency, service, external tool, or changing a recorded decision, or when a spike reaches a build-versus-buy decision.
---

# New ADR

1. List `docs/adr/` and take the highest four-digit prefix plus one (`0007-...` follows `0006-...`). Ignore `README.md` and `template.md`.
2. Slug the title in kebab case: `docs/adr/NNNN-<slug>.md`.
3. Ask for, or find, the GitHub issue the decision belongs to (`gh issue list --repo dakewamama/TSIX --search "<ID>"`).
4. Write the file with this template:

```markdown
# NNNN. <Title>

- Status: Proposed
- Date: YYYY-MM-DD
- Issue: #<n> (<ID>)
- Deciders: <names>
- Supersedes: <ADR or "none">

## Context

<The forces at play: requirements, constraints, spec REQ IDs, evidence from spikes.>

## Decision

<What we will do, stated in one or two sentences, then the details.>

## Alternatives considered

| Option | Why not |
|---|---|

## Consequences

- Positive:
- Negative:
- Follow-up issues:
```

5. For a spike decision, link the selection gate record in `docs/research/`.
6. Add a row to the index table in `docs/adr/README.md`.
7. Status stays `Proposed` until the team accepts it in review. To change an Accepted ADR, write a new one that supersedes it and set the old one's status to `Superseded by NNNN`.

Plain prose. No em dashes, no emojis.
