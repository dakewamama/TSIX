# 0001. Record architecture decisions

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Team
- Roadmap issue: F-06

## Context

TSIX is built by a team of three and by AI coding agents. Choices about languages, dependencies and protocols get re-argued when the reasoning is not written down, and agents cannot infer intent from code alone.

## Decision

Every significant decision is recorded as an ADR in `docs/adr/`, numbered sequentially, using this MADR-lite template (Status, Date, Deciders, Context, Decision, Alternatives considered, Consequences, References).

An ADR is required before:
- adding a runtime dependency, framework or external service;
- adding a deployable service or Solana program;
- changing a public contract (OpenAPI, event schema, program interface) in a breaking way.

ADRs are created with the `new-adr` project skill. Statuses: Proposed, Accepted, Superseded by NNNN, Rejected. Accepted ADRs are never edited for substance; a new ADR supersedes them.

## Alternatives considered

- Wiki or Google Doc decisions: not versioned with the code and invisible to agents working in the repo.
- Decisions only in PR descriptions: hard to find later and not indexed.

## Consequences

- Reviewers can reject a PR that adds a dependency without an ADR.
- Agents are told in AGENTS.md to check `docs/adr/` before proposing alternatives.
- Small overhead per decision.

## References

- docs/architecture/system-design.md section 9
- ADR 0022
