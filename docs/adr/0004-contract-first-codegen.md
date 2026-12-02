# 0004. Contract-first APIs and code generation

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Team
- Roadmap issue: F-08

## Context

Two independent services, two SDKs, an MCP server and an indexer must agree on request, response and event shapes. Hand-written clients drift, and drift in a payments system becomes money bugs.

## Decision

Contracts are the source of truth and live in `contracts/`:
- External HTTP APIs: OpenAPI 3.1 (`contracts/openapi/payments.v1.yaml`, `agent-control.v1.yaml`), linted with Spectral. Go server stubs via oapi-codegen (strict server); TS SDK via `@hey-api/openapi-ts`; Python SDK via `openapi-python-client`. agent-control's spec is checked against its utoipa output.
- Events and shared records: JSON Schema in `contracts/events/`, including the six spec records (ADR 0006).
- On-chain: Anchor IDL fed to Codama, generating TS (`@solana/kit`) and Rust clients into `clients/`.

`mise run gen` regenerates everything; CI runs `gen:check` and fails on any diff. Generated directories are read-only for people and agents.

## Alternatives considered

- Code-first (generate the spec from handlers): the contract changes as a side effect of refactors.
- Protobuf via buf for events: webhooks and the indexer already speak JSON; it adds a toolchain for little gain.
- Hand-written SDKs: drift and duplicated effort across two languages.

## Consequences

- API changes start with a spec PR, which is easy to review.
- Generator limits (oapi-codegen supports only common OpenAPI 3.1 features) constrain spec style.
- Hooks block edits to generated paths (ADR 0022).

## References

- docs/architecture/system-design.md section 7
