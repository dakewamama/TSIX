# Roadmap tooling

`roadmap.json` is the source for the GitHub milestones, labels, epics and issues, and for `docs/roadmap.md`. `map.json` maps roadmap IDs to GitHub issue numbers.

| Command | Does |
|---|---|
| `node tools/roadmap/create.mjs all` | Creates missing labels, milestones and issues, rewrites issue bodies, links sub-issues. Safe to rerun: existing issues are matched by title. |
| `node tools/roadmap/create.mjs bodies` | Only rewrites issue and epic bodies |
| `node tools/roadmap/render.mjs docs/roadmap.md` | Regenerates the roadmap document |

To add work: append an entry to `issues` in `roadmap.json`, run `create.mjs all`, then `render.mjs`. Issue state (open, closed, assignees) lives on GitHub, not here.
