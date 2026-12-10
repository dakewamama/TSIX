# 0015. Agent spending enforcement: Swig versus custom tsix_agent_vault

- Status: Accepted
- Date: 2026-12-07
- Accepted: 2026-12-10
- Deciders: Dake, Alex, Jeremy
- Owner: Jeremy
- Roadmap issue: RS-01

## Context

Phase 2 needs on-chain budgets, permissions, delegation and revocation for agents. Swig (`swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`) provides audited programmable wallets with roles, token spending limits, slot-based recurring windows, destination token-account restrictions, program allowlists, session keys and immediate revocation. The fallback is a custom `tsix_agent_vault` program.

[RS-01](../research/rs-01-swig.md) exercised the deployed devnet Swig program (`swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`) on Solana devnet and inspected `anagrambuild/swig-wallet` (`c6412783`) and `anagrambuild/swig-protocol-sdk` (`6e21dfda`). It confirmed that Swig enforces single-agent spending limits, slot-windowed recurring caps, ATA destination limits, program allowlists, session expiry and immediate revocation on-chain, while surfacing three constraints:

1. `swig` and `swig-sdk` (`3.0.0`) are licensed AGPL-3.0 and `swig-sdk` depends on `solana-sdk 4.0.1`, while `@swig-wallet/kit@3.0.0` targets `@solana/kit 2.x` rather than TSIX's `@solana/kit 8.6.0`.
2. Swig roles are flat: it has no parent-child hierarchical delegation (depth up to 3 charging ancestors), no cross-mint USD normalization, no separate per-tx cap alongside rolling 24h/30d/lifetime rings, and destination limits bind to a destination ATA rather than a merchant owner wallet.
3. Swig emits no Anchor `emit_cpi!` events and has no `PendingApproval` payload-hash PDA.

## Decision

Adopt Swig (`swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`) through a lightweight internal adapter in `agent-control` (`AC-03`) for Phase 2 MVP on-chain spending enforcement, and keep `tsix_agent_vault` deferred behind `RS-10`:

- Build compact Swig instruction encoding directly in `agent-control` (and TS helpers on `@solana/kit 8.6.0` as needed) rather than linking `swig-sdk` (AGPL-3.0, `solana-sdk 4.0.1`) or `@swig-wallet/kit` (`@solana/kit 2.x`).
- Enforce per-agent roles, per-mint `TokenLimit` / `TokenRecurringLimit` (slot windows), `TokenDestinationLimit` (per merchant ATA), `Program` allowlists, `Ed25519Session` keys and immediate `RemoveAuthorityV1` revocation on-chain through Swig.
- `chain-indexer` (`IX-01`) classifies Swig transactions by instruction discriminator and token balance deltas instead of `emit_cpi!` events.
- `AC-08` approvals bind to owner co-signatures (capstone model) or Swig `ProgramExec` / multisig roles rather than a custom `PendingApproval` PDA.
- `RS-10` (Experiment 3) tests Swig `AuthorizationLock` (`AddAuthorizationLockV1` / `RemoveAuthorizationLockV1`) for shared exposure across direct payments and metered sessions. If `RS-10` shows Swig cannot enforce shared exposure, or if depth-3 ancestor-charging delegation (`AC-09`) becomes mandatory for launch, revisit `tsix_agent_vault` in a superseding ADR.

## Alternatives considered

| Option | Why not |
|---|---|
| Build custom `tsix_agent_vault` now | Duplicates audited custody, spending-limit, session and revocation primitives already live on devnet/mainnet and adds a major program security audit before MVP. |
| Depend directly on `swig-sdk` (`3.0.0`) and `@swig-wallet/kit` (`3.0.0`) | `swig-sdk` introduces AGPL-3.0 licensing and `solana-sdk 4.0.1` conflicts with TSIX's Rust `1.89` / `solana-v3` workspace; `@swig-wallet/kit` conflicts with `@solana/kit 8.6.0`. |

## Consequences

- Positive: Reuses an audited, live on-chain enforcement program (`Accretion 2025`, `Halborn Aug 2026`); unblocks `RS-09`, `RS-10` and `AC-03` without writing or auditing a custom vault program.
- Negative: `AC-09` hierarchical ancestor-charging budgets, cross-mint USD normalization and rolling 24h/30d ring windows are not native in Swig and must be deferred or handled off-chain (clearly marked outside on-chain enforcement); `agent-control` must maintain a small internal Swig instruction encoder.
- Follow-up issues: `RS-09` (#41), `RS-10` (#42), `AC-03` (#73), `AC-08` (#78), `AC-09` (#79).

## References

- Selection gate record: [docs/research/rs-01-swig.md](../research/rs-01-swig.md)
- AC-03 implementation record: [docs/research/ac-03-swig-adapter.md](../research/ac-03-swig-adapter.md)
- [docs/architecture/system-design.md](../architecture/system-design.md) sections 0.3 and 4
- [ADR 0025](0025-build-vs-buy-gate.md) (Build-versus-buy selection gate)
