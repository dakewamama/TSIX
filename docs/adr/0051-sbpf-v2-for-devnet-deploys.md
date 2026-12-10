# 0051. Build programs for SBPF v2 so devnet accepts deploys

- Status: Proposed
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

Devnet now reports Agave `4.5.0-rc.1`. `solana feature status --url devnet` shows SBPF v1 (SIMD-0166) and v2 (SIMD-0173, SIMD-0174) deployment active, and v3 (SIMD-0178, SIMD-0179, SIMD-0189) inactive. The v0 ELF (`e_flags` 0) is outside the version range devnet accepts for new deployments. Existing v0 programs, including the capstone program, still execute, but an upgrade with a v0 build would hit the same error.

## Decision

Build every program with `--tools-version v1.52 --arch v2`. `TSIX_SBPF_ARCH` in `mise.toml`, `SBPF_ARCH` in CI, `tools/scripts/devnet.mjs` and `tools/scripts/settlement-devnet.mjs` all change from `v0` to `v2`. The platform-tools version stays at v1.52.

This supersedes the `--arch v0` line of the ADR 0009 addendum. The rest of ADR 0009 is unchanged.

## Alternatives considered

- SBPF v1: also enabled on devnet, but v2 is the highest enabled version. Picking it covers a cluster that only accepts the newest enabled version for deployment.
- SBPF v3 with platform-tools v1.57 (the Anchor 1.2.2 default): v3 is inactive on devnet, so the deploy would fail the same way.
- Deploy to localnet only: the capstone spec and PP-01 need a devnet deployment.

## Consequences

- `cargo build-sbf --tools-version v1.52 --arch v2` builds `tsix_payments`, and its 10 LiteSVM tests pass against that build (Agave 3.1.14 crates, recorded 2026-12-10). The same flags build `tsix_agent_payments` (`e_flags` 2), and its 23 tests pass against that build, including the REQ-18 fuzz test.
- The deployed capstone program stays v0 until someone upgrades it, which now needs a v2 build.
- If devnet later disables v2 deployment or activates v3 only, this pin needs revisiting with the toolchain move to Agave 4.x.

## References

- [ADR 0009](0009-anchor-agave-testing.md) addendum
- `docs/runbooks/settlement-devnet.md`
