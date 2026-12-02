---
paths:
  - "clients/**"
  - "**/generated/**"
  - "**/_generated/**"
  - "services/payments-core/internal/gen/**"
  - "target/**"
---

# Generated code

These files are produced by `mise run gen` and are read-only.

| Generated path | Source | Generator |
|---|---|---|
| `clients/**` | `target/idl/*.json` from `anchor build` | Codama |
| `services/payments-core/internal/gen/**` | `contracts/openapi/payments.v1.yaml`, `services/payments-core/db/queries/*.sql` | oapi-codegen, sqlc |
| `sdks/ts/**/generated/**` | `contracts/openapi/*.yaml` | `@hey-api/openapi-ts` |
| `sdks/python/**/_generated/**` | `contracts/openapi/*.yaml` | openapi-python-client |

To change generated output: edit the source, run `mise run gen`, and commit both in the same PR. If the generator itself is wrong, fix its config or open an issue; never patch the output.
