# sdks

Client SDKs (`ts/`, `python/`) and agent framework adapters. Owner: Alex.

## Rules

- API clients are generated from `contracts/openapi/` (TS: `@hey-api/openapi-ts`, Python: `openapi-python-client`) into `generated/` or `_generated/`. Never edit generated code; run `mise run gen`.
- Hand-written code wraps the generated client: request signing, idempotency keys, the `Money` type, webhook signature verification, payment request parsing.
- `Money` holds an integer amount (`bigint` in TS, `int` in Python) plus a mint. Constructors reject floats.
- Public API changes follow semver and need a changelog entry via release-please.
- Adapters (Vercel AI SDK, OpenAI Agents SDK, LangChain) expose the same verbs: budget, inspect, pay, status, approval.
- Python uses uv; TS uses pnpm. No other package managers.

## Tests

- TS: `pnpm --filter "./sdks/ts/**" test`. Python: `uv run pytest` in `sdks/python`.
