# 0051. Build programs for SBPF V3 so devnet accepts deploys

- Status: Accepted
- Date: 2026-12-10
- Deciders: Dake, Alex, Jeremy
- Owner: Alex
- Roadmap issue: PP-01

## Context

The ADR 0009 addendum pins `--tools-version v1.52 --arch v0` for Agave 3.1.14. The capstone program deployed with that build on 2026-12-02.

On 2026-12-10 the first `tsix_payments` devnet deploy failed at `DeployWithMaxDataLen` with `invalid account data for instruction`. The upload itself had succeeded: buffer `FedxGXx825mVNCdxpnCXRsAFDXZeGRrdcvDx2cDC6QdD` held the local `.so` byte for byte. Simulating the deploy instruction against that buffer on devnet (signature verification off, nothing sent) logged:

```text
Detected sbpf_version required by the executable which are not enabled
```

A v2 build (`--arch v2`) failed the same way, in a real run and in simulation.

Devnet reports Agave `4.5.0-rc.1`. In that release `program-runtime/src/deploy.rs` narrows the deployment environment to `SBPFVersion::V3..` when the feature `disable_sbpf_v0_v1_v2_deployment` (`B8JJXCy5amZyWG9r7EnUYLwzXSXTxG7GZ1qZ1qggo83g`) is active. On devnet that feature account exists and records activation at slot 528768000. The Agave 3.1.14 CLI does not know this feature, so `solana feature status` does not list it. Execution still accepts V0 through V3, so existing v0 programs, including the capstone program, keep running; an upgrade of them needs a V3 build.

Platform-tools v1.52 has no standard library for the `sbpfv3-solana-solana` target. v1.56 does.

## Decision

Build every program with `--tools-version v1.56 --arch v3`. `TSIX_PLATFORM_TOOLS` and `TSIX_SBPF_ARCH` in `mise.toml`, `PLATFORM_TOOLS` and `SBPF_ARCH` in CI, `tools/scripts/devnet.mjs` and `tools/scripts/settlement-devnet.mjs` change accordingly.

This supersedes the build flag line of the ADR 0009 addendum. The rest of ADR 0009, including Agave 3.1.14 for the CLI and the LiteSVM crates, is unchanged.

## Alternatives considered

- SBPF v1 or v2: refused by the same deployment gate (v2 verified by simulation on 2026-12-10).
- Platform-tools v1.57 (the Anchor 1.2.2 default): also builds V3, but v1.56 is already installed and works with the committed `Cargo.lock`. Moving to v1.57 belongs with the Agave 4.x move.
- Deploy to localnet only: the capstone spec and PP-01 need a devnet deployment.

## Consequences

- Recorded 2026-12-10 in WSL Ubuntu with Agave 3.1.14: `cargo build-sbf --tools-version v1.56 --arch v3` builds `tsix_payments` (`e_flags` 3) and its 10 LiteSVM tests pass against that build. The same flags build `tsix_agent_payments` (`e_flags` 3) and its 23 tests pass, including the REQ-18 fuzz test.
- Machines that build programs need platform-tools v1.56. `cargo build-sbf` downloads it on first use.
- Deploying needs an Agave 4.x CLI. The 3.1.14 CLI (solana-sbpf 0.13) refuses the V3 ELF before sending anything: with feature verification it reports the version as not enabled, and with `--skip-feature-verify` it fails with `invalid file header`. The deployer puts Agave `4.5.0-rc.1` (the devnet version, installed side by side) first on `PATH` and keeps 3.1.14 after it for `cargo build-sbf`, which the 4.5 release does not ship. Recorded 2026-12-10 on a local `4.5.0-rc.1` test validator: the V3 `tsix_payments` build deploys, and the v0 build is refused with `enabled: v3 to v3`.
- Local validators need Agave 4.x too. A 3.1.14 `solana-test-validator` loads the V3 `.so` at genesis but refuses to run it (`Program is not deployed`, `UnsupportedProgramId`); a 4.5.0-rc.1 validator runs it. `tools/scripts/lib/agave.mjs` stops `e2e-localnet.mjs`, `e2e-settlement-localnet.mjs`, `devnet.mjs` and `settlement-devnet.mjs` with the PATH fix when an older Agave is first on PATH, `mise run setup` checks for `solana-cli 4.5.0-rc.1` and `solana-cargo-build-sbf 3.1.14`, and the mise PATH lists 4.5.0-rc.1 before 3.1.14. Recorded 2026-12-11 in WSL with 4.5.0-rc.1 first: the capstone e2e passed 15/15 and the settlement e2e paid and refused the replay on the V3 builds.
- The deployed capstone program stays v0 until someone upgrades it.

## References

- [ADR 0009](0009-anchor-agave-testing.md) addendum
- Agave `v4.5.0-rc.1`: `program-runtime/src/deploy.rs`, `feature-set/src/lib.rs`
- `docs/runbooks/settlement-devnet.md`
