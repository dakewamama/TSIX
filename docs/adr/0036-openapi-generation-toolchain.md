# 0036. Pin the OpenAPI generation toolchain

- Status: Proposed
- Date: 2026-12-04
- Issues: #16 (F-08), #47 (PC-03), #82 (AP-02), #83 (AP-03)
- Deciders: Alex
- Supersedes: none

## Context

ADR 0004 selects OpenAPI as the source of the public Go server and SDK clients. The contracts must regenerate and validate without an Anchor build.

## Decision

Pin oapi-codegen v2.8.2 for the strict Chi Payments Core server and Chi v5.5.0 for routing. The generated probe handlers have no separate oapi-codegen runtime import.

Pin `@hey-api/openapi-ts` 0.97.0 and TypeScript 5.9.3 in the TypeScript SDK. This isolates the generator's compiler API from the TypeScript 7 compiler used elsewhere in the workspace. Pin openapi-python-client 0.29.1 and Ruff 0.15.7 for Python generation, with attrs and HTTPX pinned in the SDK lockfile.

Keep Codama and OpenAPI checks independently runnable. CI runs OpenAPI drift detection when contracts, generators, their inputs or generated files change.

## Alternatives considered

| Option | Reason |
| --- | --- |
| Regenerate every client in the Anchor job | Contract-only changes would require Solana toolchains and a program IDL. |
| Hand-code SDK models and routes | The implementations could diverge from the published contracts. |

## Consequences

Generated code is committed and can be checked on a clean checkout. Generator versions are explicit. Go and Python isolated tool runners resolve their own tool dependency graphs.
