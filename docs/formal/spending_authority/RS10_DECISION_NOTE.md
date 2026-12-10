# RS-10 Decision Note: Shared Exposure, ADR 0015 Impact, and Velon Reuse Boundary

- Roadmap issues: [Issue #42 (`RS-10`)](https://github.com/dakewamama/TSIX/issues/42), [Issue #44 (`RS-12`)](https://github.com/dakewamama/TSIX/issues/44), [Issue #99 (`X-02`)](https://github.com/dakewamama/TSIX/issues/99)
- Related ADRs: `docs/adr/0015-agent-enforcement-swig-vs-vault.md` (Accepted 2026-12-10), `docs/adr/0047-payment-channels-metered-sessions.md`
- Formal artifacts: `SpendingAuthority/RS10SharedExposure.lean`, `SpendingAuthority/Verdict.lean` (31/31 theorems, zero `sorry`), `crates/spending_engine/tests/rs10_shared_exposure.rs`
- Velon recon source (read-only, zero code copied): `/data/workspace/velon`

## 1. Issue #42 (`RS-10`) Question and Machine-Checked Answer

Issue #42 asks whether one 100-unit budget stays consistent across a 60-unit direct payment and a 50-unit metered session across three scenarios:

1. **Scenario 1 (Direct 60, then Reserve 50)**: Under a 100-unit shared budget, a 60-unit direct payment succeeds (`spent = 60`, `reserved = 0`, `vault = 40`), and a subsequent 50-unit session reservation is refused with `Error.orgLimitExceeded` (`60 + 50 > 100`), leaving state unchanged and `WellFormed`. Proven by `rs10_scenario1_direct_then_reserve_refused`.
2. **Scenario 2 (Reserve 50, then Direct 60)**: In reversed order, a 50-unit session reservation succeeds (`spent = 0`, `reserved = 50`, `vault = 100`), and a subsequent 60-unit direct payment is refused with `Error.orgLimitExceeded` while the session remains open, leaving state unchanged and `WellFormed`. Proven by `rs10_scenario2_reserve_then_direct_refused`.
3. **Scenario 3 (Reserve 50, Settle 30, Release 20, then Direct 60)**: When the 50-unit session settles at 30, the unused 20 units return immediately to `policy.reserved` and `grant.reserved` (`spent = 30`, `reserved = 0`, `vault = 70`), so the subsequent 60-unit direct payment succeeds (`spent = 90`, `reserved = 0`, `vault = 10`, `WellFormed`). Proven by `rs10_scenario3_partial_settle_releases_budget`.

### Why Swig 3.0.0 `TokenLimit` Fails Scenario 3

As flagged by `docs/research/rs-03-payment-channels.md` (section "Spec questions", item 5), pairing Swig 3.0.0 (`TokenLimit`) with Payment Channels v1 (`open` + `settleAndSeal` + `withdrawPayer`) exposes a structural accounting asymmetry:

- Opening a 50-unit channel transfers 50 units out of the Swig wallet ATA through Swig `SignV2`, decrementing both `ataBalance` (100 to 50) and `tokenLimitRemaining` (100 to 50).
- Settling the channel at 30 and executing `withdrawPayer` transfers the unspent 20 units back from channel escrow to the Swig ATA via SPL Token without invoking Swig.
- Consequently, `ataBalance` rises back to 70 (`>= 60`), but `tokenLimitRemaining` stays stuck at 50 because Swig's `TokenLimit` is monotonic.
- A subsequent 60-unit direct payment therefore fails with `SwigError.tokenLimitExceeded` (Swig custom error `3011`) despite 70 units remaining in the ATA and only 30 units actually spent.

This counterexample is proven with zero axioms in `swig_monotonic_limit_burns_unspent_refund`, and paired with all three Spending Authority proofs on the identical 100-unit workload in `spending_authority_strictly_dominates_swig_on_rs10`. Rust parity (including multi-agent shared-budget contention across oversubscribed grants plus post-revocation settlement and expiry closure) is verified step-by-step against the Lean evaluator binary in `crates/spending_engine/tests/rs10_shared_exposure.rs`.

## 2. Impact on ADR 0015 and Issue #44 (`RS-12`)

- **Phase 2 MVP (ADR 0015 remains unchanged today)**: Swig via `agent-control` (`AC-03`) stays valid for Phase 2 MVP single-rail direct payments where no unspent session escrow must credit back to a shared limit.
- **Concrete decision boundary for `RS-12` and `X-02`**:
  - Remaining live-chain check for Issue #42 (`@rehna-jp`): exercise Swig `AuthorizationLock` (`AddAuthorizationLockV1` / `RemoveAuthorizationLockV1`) against Payment Channels v1 on a Surfpool devnet fork to determine whether `AuthorizationLock` provides releasable shared capacity or only binary lock/unlock semantics.
  - If `AuthorizationLock` cannot release unspent channel refunds back into a shared `TokenLimit`, then enabling metered sessions (`X-02`) alongside direct payments under one budget requires either:
    1. Activating `programs/tsix_agent_vault` in a superseding ADR wrapping the verified zero-dependency `crates/spending_engine/` kernel (per `ANCHOR_WRAPPER_PROPOSAL.md`), or
    2. Isolating metered-session funding into a dedicated non-shared channel budget (accepting that unused channel capacity cannot automatically refill direct-payment allowance).

## 3. Velon Integration Boundary (Read-Only Recon, Zero Code Copied)

Read-only inspection of `/data/workspace/velon` (`README.md`, `arm/src/lib.rs`, `sdk/docs/research/REUSE_BOUNDARIES.md`, `sdk/src/squads.rs`, `runtime/docs/research/SBPF_EXECUTION_IDENTITY.md`, `app/src/control.ts`) establishes four clean reuse boundaries without copying Velon crates into TSIX:

| Velon Component | Exact Velon Types / Interfaces | Mapping to TSIX Spending Authority | Boundary / Gap to Preserve |
|---|---|---|---|
| ARM (`arm/src/lib.rs`, schema `0.1`) | `Authorization`, `Subject`, `Principal`, `Resource`, `Capability::{Spend, RevokeAuthority}`, `ConstraintExpr`, `Constraint::{AmountAtMost, Before, NotBefore, AllowedProgram, Recipient}`, `UsageSemantics::{Cumulative, Recurring, OneShot}`, `Lifecycle::{Active { valid_from, valid_until }, Revoked}`, `AuthorityKind::{Direct, Administrative, Derived}`, `Enforcement::Native`, `Observability::Exact`, `AuthorizationChange`, `is_proven_subset_of`, `is_proven_attenuation_of` | `Policy` maps to `Subject::Resource(policy_pda)` + vault `Resource` + `Administrative` `RevokeAuthority` for `owner`. `Grant` maps to `Direct` `Capability::Spend` for `agent` with `AmountAtMost(mint, limit)`, `Recipient(pinned_ata)`, `AllowedProgram(LEGACY_SPL)`, and `Lifecycle::Active`/`Revoked`. Open `Session` maps to `Derived { parents: [grant_id] }` with `OneShot { consumed: Some(false) }` and half-open `valid_until: Some(expires_at)` (matching TSIX `now < expires_at`). | ARM `0.1` `UsageSemantics::Cumulative { remaining }` is a single scalar rather than separate `(spent, reserved)` counters. Project conservative `remaining = min(grant_avail, policy_avail)` on `Grant` and expose open reservations as `Derived` `Session` records (`Availability::Unknown` on `Derived` enforces fail-closed prechecks). |
| SDK Adapter & Fixtures (`sdk/src/squads.rs`, `sdk/docs/research/REUSE_BOUNDARIES.md`) | `Adapter` trait (`protocol`, `supports`, `source_requirements`, `compile_state`, `diff_transaction`, `actions`), `State`, `Context`, `Action`, `ActionKind::Revoke`, `SourceRequirements`, pinned `PROGRAM_ID` / `PROGRAM_VERSION` / `DEPLOYMENT`, 8-byte Anchor discriminators | Exact pattern for a future external Velon adapter (`velon/sdk/src/spending_authority.rs`) reading TSIX `PolicyAccount` (138B), `GrantAccount` (130B), `SessionAccount` (74B) via exact `crates/spending_engine/src/solana_adapter.rs` discriminators and emitting paired `Spend` + `RevokeAuthority` records plus `revoke_agent` instructions. | Honor `REUSE_BOUNDARIES.md`: never imitate token processing on the host (use native Mollusk / validator fixtures) and reject unknown Token-2022 extension semantics rather than mapping decode errors to `None` (directly aligned with TSIX `REQ-04` and `REQ-47`). |
| Cataloger sBPF Identity (`runtime/docs/research/SBPF_EXECUTION_IDENTITY.md`) | `ProgramData` address + finalized slot, raw ELF SHA-256, `solana-verify` normalized hash, SBPF version (`e_flags`), relocation counts (`R_BPF_64_RELATIVE`, `R_BPF_64_32`), pinned `solana-sbpf` loader revision, `SVMFeatureSet`, loaded text/RO hashes, domain-separated effective image fingerprint | Upgrades TSIX's TCB (documented in `INVARIANTS.md`) from static Program ID pinning to executable identity pinning for Swig (`e_flags = 0x3`), Payment Channels (`e_flags = 0x3`), SPL Token, and any future `tsix_agent_vault`. Detects upgrades and legacy SBPF v0/v1/v2 relocation tampering fail-closed. | Effective fingerprint depends on the supplied `SVMFeatureSet` and is not a cryptographic validator attestation; cluster feature-set witness remains an explicit operator input. |
| Console Action Protocol (`app/src/control.ts`) | `Control`, `CONTROL_API_VERSION = "1"`, `requireRelease`, `ActionState` (`PREPARING`..`VERIFIED`/`FAILED`), `ActionKind` (`"revoke" \| "cancel"`), `DEVNET_GENESIS`, `MAINNET_GENESIS`, `action()` (`X-Velon-Action`, `/revalidate`), `reviewAction()`, `verifiedAction()` | Enables reviewed browser signing and finalized post-state proof (`observation.origin === "finalized"`, `observation.slot >= receipt.slot`, matching `verification_id` and `state_version`) for TSIX `revoke_agent` and `close_session`. | In `control.ts`, `"revoke"` expects `AuthorizationChange::Removed` (`found === undefined`), while `"cancel"` expects `Changed` with `valid_until > observedAt`. TSIX `revoke_agent` keeps the `Grant` PDA on-chain (`active = false`) while open `Session` records remain settleable until `expires_at`; bridge this cleanly by projecting inactive grants as removed from active spend (or `Changed` to `Revoked`) while retaining derived `Session` entries with `valid_until = expires_at`. |

## 4. Immediate Next Integration Steps

1. Keep Velon and TSIX repositories decoupled: do not vendor Velon crates into TSIX or copy TSIX program code into Velon.
2. When wiring the Velon console or ARM adapter against TSIX, add a thin adapter in `velon/sdk/` consuming the stable discriminators, byte layouts, and PDA seed formulas frozen in `crates/spending_engine/src/solana_adapter.rs` and `ANCHOR_WRAPPER_PROPOSAL.md`.
3. Pair this decision note with Jeremy's live Surfpool `AuthorizationLock` run to close Issue #42 (`RS-10`) and feed Issue #44 (`RS-12`).
