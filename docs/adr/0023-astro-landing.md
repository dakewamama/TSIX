# 0023. Astro static landing page

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Team
- Roadmap issue: L-03

## Context

TSIX is a backend service company; the only frontend is a marketing landing page. It needs to be fast, cheap to host and easy to edit.

## Decision

Use Astro 6 with static output, Tailwind v4 and no client JavaScript islands by default, in `apps/landing`. Content lives in Markdown content collections. Deploy as static files (Fly static machine or Cloudflare Pages, decided in L-05).

## Alternatives considered

- Next.js: server runtime and client JS not needed for a static page.
- Plain HTML: no components or content collections.

## Consequences

- Same Node 22 toolchain as the rest of the TypeScript packages.
- Interactive demos, if ever needed, use isolated islands.

## References

- docs/architecture/system-design.md section 2
