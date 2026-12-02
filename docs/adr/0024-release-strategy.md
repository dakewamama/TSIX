# 0024. Release strategy

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Team
- Roadmap issue: F-12

## Context

SDKs, the MCP server and services release on different cadences. Manual changelogs and version bumps get skipped.

## Decision

- Conventional Commits on main (no AI attribution, em dashes or emojis in messages).
- release-please in manifest mode with independent versions per package.
- SDKs follow semver; HTTP APIs carry their major version in the path (`/v1`).
- Programs release through verifiable builds and a Squads multisig upgrade (Phase 2, X-07).

## Alternatives considered

- Single repo-wide version: forces releases of untouched packages.
- Changesets: JavaScript-focused; release-please covers Rust, Go and Python too.

## Consequences

- Commit messages are checked by a hook and in CI.
- Release PRs are reviewed like any other change.

## References

- docs/architecture/system-design.md section 9
