# 0028. Validate contract schemas with Ajv

- Status: Accepted
- Date: 2026-12-03
- Deciders: Team
- Owner: Alexander
- Roadmap issue: F-11

## Context

`contracts/events/` holds the six shared service contract records as JSON Schema draft 2020-12 (system design section 0.4). F-11 requires the schemas to validate their documented examples, and the money and evidence rules (integer string amounts, mint not symbol, closure evidence, settlement verification) are only real if a test proves the schemas reject the forbidden shapes. Spectral lints OpenAPI style but does not validate instances against JSON Schema.

## Decision

- Add `ajv` 8.18.0 (8.17.1 has GHSA-2g4f-4pwh-qvx6) and `ajv-formats` 3.0.1 as exact-pinned root devDependencies.
- `tools/scripts/test/contracts.test.mjs` loads every schema in strict mode (unknown keywords fail), validates each example in `contracts/events/examples/`, and asserts that mutated examples breaking one rule each are rejected.
- Shared definitions live in `common.schema.json` and are referenced by `$id`, so the six records do not repeat the money or envelope rules.

## Alternatives considered

- Python `jsonschema` through uv: adds a second runtime to a check that sits next to the Node scripts.
- Hand-written checks: re-implements JSON Schema and drifts from the schemas.
- Spectral only: no instance validation.

## Consequences

- A schema change that rejects its own example, or stops rejecting a forbidden shape, fails `test:scripts` and the CI TypeScript job.
- Services can reuse Ajv later to validate inbound events at runtime against the same files.

## References

- `contracts/events/README.md`, `tools/scripts/test/contracts.test.mjs`
- ADR 0027, F-11
