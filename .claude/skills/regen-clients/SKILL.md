---
name: regen-clients
description: Regenerate every generated client (Codama program clients, Go server stubs, sqlc, TS and Python SDKs) and verify there is no drift. Use after changing contracts, SQL queries or program IDLs, or when CI gen:check fails.
---

# Regenerate clients

1. If a program changed, run `mise run build:program` first so `target/idl/*.json` is current.
2. Run `mise run gen`.
3. Run `mise run gen:check`. It must pass with a clean diff on the second run.
4. Review `git diff --stat` for generated paths. Unexpected large changes usually mean a generator version drifted; check the pins in `mise.toml` and package manifests before committing.
5. Build and test the consumers: `mise run lint` and `mise run test`.
6. Commit the source change and the generated output in the same commit or PR.

Never hand-edit generated files to make CI pass.
