# 0009. Anchor 1.2 and Agave 3.1 toolchain; LiteSVM, Mollusk and anchor fuzz for tests

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Jeremy
- Roadmap issue: F-13

## Context

Anchor 1.x changed CPI context construction, duplicate mutable account checks, IDL publishing (Program Metadata Program) and default test templates. solana-bankrun has been deprecated since March 2025. The spec requires a fuzz test for REQ-18.

## Decision

- Anchor CLI and crates 1.2.x (1.2.2 at time of writing), installed with avm. Anchor 2.0 release candidates are not used.
- Agave (Solana CLI) 3.1.x (3.1.14), matching Anchor 1.2's default `solana-v3` crate feature.
- Unit and requirement tests: LiteSVM in Rust, one test per REQ ID on a shared fixture.
- Compute-unit benchmarks: Mollusk.
- Invariants: `anchor fuzz` (coverage-guided) for REQ-18, plus proptest for arithmetic.
- End-to-end against forked state: Surfpool.
- Clients: Codama via `anchor codama` / Codama renderers.

## Alternatives considered

- Anchor 0.31: superseded; misses 1.x safety defaults.
- Anchor 2.0-rc: not stable.
- solana-bankrun: deprecated.
- Only TypeScript Mocha tests: slower and weaker for program-level invariants.

## Consequences

- Local machines must upgrade (done on the primary machine 2026-12-02).
- On Windows the Agave installer needs admin; the release archive on PATH is the documented alternative.

## References

- docs/architecture/system-design.md sections 4 and 10

## Addendum: build flags and Windows setup (2026-12-02)

- Anchor 1.2.2 defaults to platform-tools v1.57 and SBPF v3, which target Agave 4.x. With Agave 3.1.14 we build with `--tools-version v1.52 --arch v0`. The `build:program` mise task and CI pass these flags. Revisit when the team moves to Agave 4.x.
- `Cargo.lock` is committed and seeded from the `anchor init` template so LiteSVM does not resolve Solana 4.x crates that need a newer rustc.
- On Windows without admin rights, the Agave installer and `cargo-build-sbf` fail on symlink creation (os error 1314). Workaround: extract the Agave release archive into the user profile and put its `bin` first on the user PATH; extract platform-tools v1.52 into `~/.cache/solana/v1.52` and link it with a directory junction (`mklink /J`), which needs no admin rights.
- The program keypair is not committed. CI builds with `--ignore-keys`. Deployers hold the keypair for program ID `8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN` out of band.
