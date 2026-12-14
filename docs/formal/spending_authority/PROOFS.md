# Spending Authority Proof Ledger

All theorems below are checked by Lean 4.36.0 (`leanprover/lean4:v4.36.0`, Lake 5.0.0) with zero external Mathlib dependencies, zero `sorry`, zero `admit`, zero custom `axiom` declarations, and zero `native_decide` or compiler trust axioms.

Axiom dependencies are audited mechanically by `SpendingAuthority/Verdict.lean` via `#print axioms` during `lake build`.

## Proof Architecture

- `SpendingAuthority/Errors.lean`: 25 named error variants mirrored 1:1 in Rust.
- `SpendingAuthority/State.lean`: account structures, canonical PDA seed tuples (`PolicyKey`, `GrantKey`, `SessionKey`, `ReceiptKey`), `WorldState`, checked `u64` helpers (`checkedAdd`, `checkedSub`), list lookup/update helpers, and `foldl` conservation sums.
- `SpendingAuthority/Transitions.lean`: all 9 protocol instructions (`IX-01` through `IX-09`), external environment `strayDeposit`, total dispatcher `step`, and multi-step `execTrace`.
- `SpendingAuthority/Invariants.lean`: `KeysUnique`, per-account bounds, `inv_bounds`, `inv_relational`, `inv_org_cap`, `inv_grant_cap`, `inv_conservation`, `inv_solvency`, `InitializedWellFormed`, and `WellFormed`.
- `SpendingAuthority/Proofs.lean`: list and `foldl` conservation lemmas, base case, all 10 per-transition preservation proofs, single-step and trace inductive lifts, and 12 explicit security and replay theorems.
- `SpendingAuthority/Witness.lean`: concrete 12-step non-vacuity witness executing all 10 transitions from `WorldState.empty` to an audited terminal `WellFormed` state.
- `SpendingAuthority/RS10SharedExposure.lean`: Issue #42 (`RS-10`) shared-exposure proofs covering Scenarios 1 through 3, source-level Swig 3.0.0 `TokenLimit` and `TokenRecurringLimit` + Payment Channels v1 models (within-window refund refusal and post-window refill), and `rs10_workload_comparison` comparing both models on this 100-unit workload.
- `SpendingAuthority/Verdict.lean`: `#print axioms` gate covering all 32 top-level theorems.
- `SpendingAuthority/EvalMain.lean`: standalone executable (`spending_authority_eval`) that evaluates newline-delimited ASCII instructions directly through `Transitions.step` for Lean-vs-Rust differential equivalence testing.

## Top-Level Theorem Table (32 Theorems)

| # | Theorem | Module | Plain English Statement | Reported Axioms |
|---|---|---|---|---|
| 1 | `initialState_wellFormed` | `SpendingAuthority.Proofs` | Empty initial state satisfies `WellFormed`. | `[propext]` |
| 2 | `initializePolicy_preserves_wellFormed` | `SpendingAuthority.Proofs` | Valid `IX-01 initializePolicy` preserves `WellFormed`. | `[propext, Classical.choice, Quot.sound]` |
| 3 | `deposit_preserves_wellFormed` | `SpendingAuthority.Proofs` | Valid `IX-02 deposit` preserves `WellFormed`. | `[propext, Quot.sound]` |
| 4 | `grantAgent_preserves_wellFormed` | `SpendingAuthority.Proofs` | Valid `IX-03 grantAgent` preserves `WellFormed`. | `[propext, Classical.choice, Quot.sound]` |
| 5 | `directPay_preserves_wellFormed` | `SpendingAuthority.Proofs` | Valid `IX-04 directPay` preserves `WellFormed`. | `[propext, Classical.choice, Quot.sound]` |
| 6 | `reserveSession_preserves_wellFormed` | `SpendingAuthority.Proofs` | Valid `IX-05 reserveSession` preserves `WellFormed`. | `[propext, Classical.choice, Quot.sound]` |
| 7 | `settleSession_preserves_wellFormed` | `SpendingAuthority.Proofs` | Valid `IX-06 settleSession` preserves `WellFormed`. | `[propext, Classical.choice, Quot.sound]` |
| 8 | `revokeAgent_preserves_wellFormed` | `SpendingAuthority.Proofs` | Valid `IX-07 revokeAgent` preserves `WellFormed`. | `[propext, Quot.sound]` |
| 9 | `closeSession_preserves_wellFormed` | `SpendingAuthority.Proofs` | Valid `IX-08 closeSession` preserves `WellFormed`. | `[propext, Quot.sound]` |
| 10 | `withdrawUnreserved_preserves_wellFormed` | `SpendingAuthority.Proofs` | Valid `IX-09 withdrawUnreserved` preserves `WellFormed`. | `[propext, Quot.sound]` |
| 11 | `strayDeposit_preserves_wellFormed` | `SpendingAuthority.Proofs` | Valid external `strayDeposit` preserves `WellFormed`. | `[propext, Quot.sound]` |
| 12 | `step_preserves_wellFormed` | `SpendingAuthority.Proofs` | Every valid single-step transition preserves `WellFormed`. | `[propext, Classical.choice, Quot.sound]` |
| 13 | `trace_preserves_wellFormed` | `SpendingAuthority.Proofs` | Any valid multi-step trace `List Instruction` preserves `WellFormed`. | `[propext, Classical.choice, Quot.sound]` |
| 14 | `directPay_replay_impossible` | `SpendingAuthority.Proofs` | Once a receipt for `(grant, paymentId)` exists, `directPay` cannot succeed again. | `[propext]` |
| 15 | `reserveSession_replay_impossible` | `SpendingAuthority.Proofs` | Once a session for `(grant, sessionId)` exists, `reserveSession` cannot succeed again. | `[propext]` |
| 16 | `revoked_grant_blocks_directPay` | `SpendingAuthority.Proofs` | Any grant with `active = false` blocks `directPay` regardless of parameters. | `[propext]` |
| 17 | `revoked_grant_directPay_returns_grantInactive` | `SpendingAuthority.Proofs` | Under valid token program, mint, and agent auth, a revoked grant fails `directPay` with `Error.grantInactive` before receipt uniqueness checks. | `[propext, Classical.choice, Quot.sound]` |
| 18 | `revoked_grant_blocks_reserveSession` | `SpendingAuthority.Proofs` | Any grant with `active = false` blocks `reserveSession` regardless of parameters. | `[propext]` |
| 19 | `revoked_grant_reserveSession_returns_grantInactive` | `SpendingAuthority.Proofs` | Under valid agent auth, a revoked grant fails `reserveSession` with `Error.grantInactive` before session id uniqueness checks. | `[propext, Classical.choice, Quot.sound]` |
| 20 | `revoked_grant_allows_settle_and_close` | `SpendingAuthority.Proofs` | On any `WellFormed` state, an `Open` session remains settleable before `expiresAt` and closeable by owner anytime or anyone at/after `expiresAt`, even when `grant.active = false`. | `[propext, Classical.choice, Quot.sound]` |
| 21 | `terminal_session_immutable` | `SpendingAuthority.Proofs` | Once a session is `Settled` or `Closed`, no `step` mutates it, and both `settleSession` and `closeSession` return `.error`. | `[propext]` |
| 22 | `strayDeposit_preserves_caps` | `SpendingAuthority.Proofs` | External `strayDeposit` leaves `policy`, `grants`, `sessions`, and `receipts` unchanged and adds `amount` to `vaultBalance`. | none |
| 23 | `withdrawUnreserved_preserves_solvency` | `SpendingAuthority.Proofs` | `withdrawUnreserved` leaves `policy.spent` and `policy.reserved` unchanged and preserves `policy.reserved <= vaultBalance`. | `[propext, Quot.sound]` |
| 24 | `non_legacy_spl_rejected` | `SpendingAuthority.Proofs` | Any `tokenProgram != .legacySpl` fails across all six token-aware instructions (`initializePolicy`, `deposit`, `grantAgent`, `directPay`, `settleSession`, `withdrawUnreserved`). | `[propext]` |
| 25 | `wrong_mint_rejected` | `SpendingAuthority.Proofs` | Any `mint != policy.mint` fails across all five post-init mint-checked instructions (`deposit`, `grantAgent`, `directPay`, `settleSession`, `withdrawUnreserved`). | `[propext, Classical.choice, Quot.sound]` |
| 26 | `lifecycle_trace_non_vacuous` | `SpendingAuthority.Witness` | Concrete 12-step execution across all 10 transitions (including partial settle after revoke, permissionless close at expiry, stray deposit, and unreserved withdrawal) succeeds from `WorldState.empty` and reaches a `WellFormed` final state with `vaultBalance = 300`, `spent = 330`, `reserved = 0`. | `[propext, Classical.choice, Quot.sound]` |
| 27 | `rs10_scenario1_direct_then_reserve_refused` | `SpendingAuthority.RS10SharedExposure` | Under a 100-unit shared budget, a 60-unit `directPay` succeeds (`spent = 60`, `reserved = 0`, `vaultBalance = 40`, `WellFormed`) and a subsequent 50-unit `reserveSession` fails with `Error.orgLimitExceeded`, leaving state unchanged. | `[propext, Classical.choice, Quot.sound]` |
| 28 | `rs10_scenario2_reserve_then_direct_refused` | `SpendingAuthority.RS10SharedExposure` | Reversed order: under a 100-unit shared budget, a 50-unit `reserveSession` succeeds (`spent = 0`, `reserved = 50`, `vaultBalance = 100`, `WellFormed`) and a subsequent 60-unit `directPay` fails with `Error.orgLimitExceeded`, leaving state unchanged. | `[propext, Classical.choice, Quot.sound]` |
| 29 | `rs10_scenario3_partial_settle_releases_budget` | `SpendingAuthority.RS10SharedExposure` | A 50-unit `reserveSession` settling at 30 releases 20 units back to the shared budget, so a subsequent 60-unit `directPay` succeeds (`spent = 90`, `reserved = 0`, `vaultBalance = 10`, `WellFormed`). | `[propext, Classical.choice, Quot.sound]` |
| 30 | `swig_monotonic_limit_burns_unspent_refund` | `SpendingAuthority.RS10SharedExposure` | In the source-level Swig 3.0.0 non-recurring `TokenLimit` + Payment Channels v1 model (`anagrambuild/swig-wallet@c6412783`), after opening a 50-unit channel, settling at 30, and refunding 20 via `withdrawPayer`, the ATA holds 70 units yet a 60-unit direct transfer fails with `SwigError.permissionDeniedInsufficientBalance` (custom error `3011`) because `tokenLimitRemaining` stays at 50. | none |
| 31 | `swig_recurring_limit_within_window_and_refill` | `SpendingAuthority.RS10SharedExposure` | In the source-level Swig 3.0.0 `TokenRecurringLimit` + Payment Channels v1 model (`token_recurring_limit.rs:48-61` at `c6412783`), within one slot window (`slot - lastReset <= window`, boundary `slot = 100`), a 20-unit `withdrawPayer` refund leaves `currentAmount = 50` and refuses a 60-unit direct transfer with `SwigError.insufficientFunds`; once `slot - lastReset > window` (`slot = 101`), `currentAmount` refills to `limit = 100` and the 60-unit direct transfer succeeds (`ataBalance = 10`, `currentAmount = 40`). | none |
| 32 | `rs10_workload_comparison` | `SpendingAuthority.RS10SharedExposure` | Compares all three RS-10 Spending Authority workload runs with the source-level Swig `TokenLimit` counterexample on this specific 100-budget / 100-funded workload. | `[propext, Classical.choice, Quot.sound]` |

## Consuming This Specification Under ADR 0015

`docs/adr/0015-agent-enforcement-swig-vs-vault.md` (Accepted 2026-12-10) and `docs/adr/0053-consolidated-platform-architecture.md` (Accepted 2026-12-14) adopt Swig via `agent-control` (`AC-03`) for Phase 2 MVP and keep a custom `tsix_agent_vault` program deferred unless post-MVP requirements need automatic in-window session capacity release or depth-3 ancestor-charging delegation:

- **For `RS-10` against Swig (`AuthorizationLock`)**: the six global invariants in `INVARIANTS.md` and the 56-item requirement matrix in `properties.json` complement the empirical Surfpool run in `docs/research/rs-10-shared-exposure.md`.
- **If `RS-10` or `AC-09` triggers a superseding ADR selecting `tsix_agent_vault`**: the program can wrap the zero-dependency `crates/spending_engine/` kernel directly so its accounting transitions match `Transitions.lean` 1:1 while the Anchor wrapper supplies the TCB layer (PDA derivation, signer checks, discriminator checks, `Clock` sysvar, and legacy SPL `transfer_checked` CPIs).

## Differential Equivalence Gate (Lean vs Rust)

To close the refinement gap between `SpendingAuthority/Transitions.lean` and the pure Rust accounting kernel in `crates/spending_engine/`, `SpendingAuthority/EvalMain.lean` compiles to a native Lean executable (`spending_authority_eval`) that executes `Transitions.step` over a deterministic line-delimited ASCII stdin/stdout protocol and emits either a canonical `OK <state summary>` line or `ERR <ExactErrorVariant>`.

`crates/spending_engine/tests/differential_lean.rs` spawns `spending_authority_eval` once when `SPENDING_AUTHORITY_LEAN_BIN` is set and drives 2,596 deterministic steps across 22 resets:

- Targeted edge suite covering all 10 instruction kinds, timestamp boundary triples (`now == expiresAt - 1`, `now == expiresAt`, `now == expiresAt + 1`), `GrantInactive` priority ahead of `PaymentIdAlreadyUsed` and `SessionIdAlreadyUsed`, wrong-mint and non-legacy SPL rejection, self-vault recipient rejection, `u64::MAX` overflow checks, stray deposits, and post-revocation settle and close.
- 20 seeded multi-agent adversarial traces (2,500+ randomized steps) verifying exact step-by-step equality on both `OK` state summaries and all 22 Rust-reachable `ERR` constructor names.
- When `SPENDING_AUTHORITY_LEAN_BIN` is unset (for standard Rust CI without Lean installed), the test prints a short skip notice and exits cleanly; `./docs/formal/spending_authority/verify.sh` always builds `spending_authority_eval`, sets `SPENDING_AUTHORITY_LEAN_BIN`, and fails if the differential test skips.

## Repeatable Verification Commands

```text
./docs/formal/spending_authority/verify.sh
```

Or step by step:

```text
cd docs/formal/spending_authority
lake build
lake env lean SpendingAuthority/Verdict.lean
node check_ledger.mjs
SPENDING_AUTHORITY_LEAN_BIN="$PWD/.lake/build/bin/spending_authority_eval" \
  cargo test -p spending_engine --test differential_lean -- --nocapture
```
