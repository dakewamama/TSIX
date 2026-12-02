# docs

## Layout

- `architecture/system-design.md`: the system design. Section 0 summarizes the capstone spec, which wins over everything else for Phase 1.
- `adr/`: Architecture Decision Records. Create with the `new-adr` skill. Never edit an Accepted ADR's decision; supersede it with a new ADR.
- `roadmap.md`: milestones and issue IDs, generated from the roadmap data. Issue state lives on GitHub.
- `runbooks/`: operational procedures.
- `research/`: M2 spike and experiment evidence (selection gate records).

## Rules

- Plain, direct prose. No em dashes, no emojis, no marketing tone.
- Diagrams in Mermaid so they render on GitHub.
- When code changes a documented decision, update the doc in the same PR.
- A spike is not done until its selection gate record is written: repository, license, pinned commit, SDK version, network, program ID, runnable test evidence.
