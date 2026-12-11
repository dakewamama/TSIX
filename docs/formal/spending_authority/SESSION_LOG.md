# Spending Authority Formal Verification Session Log

Repository: `dakewamama/TSIX`
Branch: `feat/dake-formal-spending-authority`
Base commit: `eeacc14` (`Merge pull request #146 from dakewamama/feat/PC-06-postgres-ledger`)
Scope: Turbin3 Capstone Deliverable 2, Shared Stablecoin Spending Authority (formal-first Lean 4 model, zero-sorry proofs, pure Rust accounting kernel, stateful fuzzing, and bounded integration).

## Summary Table

| Step | Date (WAT) | Commit | Scope | Verification Status |
|---|---|---|---|---|
| Step 0 | 2026-12-08 00:53:42 - 00:58:17 WAT | `ad21200` | Repo recon, branch lock, hook setup, toolchain audit | PASS (paused for ownership and toolchain sync) |
| Step 1 | 2026-12-08 01:04:30 - 01:06:55 WAT | `f73b54d` | Lean 4 scaffold, state model, and 10 total transition functions | PASS (`lake build` 10 jobs, 0 warnings, 0 errors) |
| Step 2 | 2026-12-08 13:54:58 - 14:13:08 WAT | `5443d91` | Mint/init hardening, WellFormed invariants, 25 zero-sorry proofs, axiom gate | PASS (`lake clean && lake build` 16 jobs, 9.76s, 0 warnings, 0 sorryAx) |
| Step 3 | 2026-12-08 14:20:48 - 14:27:44 WAT | `bb1a1f9` | Non-vacuity witness, INVARIANTS.md, PROOFS.md, properties.json, check_ledger.mjs | PASS (`lake build` 18 jobs, 26/26 theorems, `check_ledger.mjs` 50/50) |
| Step 4 | 2026-12-09 23:26:10 - 23:27:53 WAT | `a7aa7fb` | Zero-dependency pure Rust accounting kernel (`crates/spending_engine/`) | PASS (`cargo fmt --check`, `clippy -D warnings`, `cargo test -p spending_engine`) |
| Step 5 | 2026-12-09 23:28:59 - 23:31:25 WAT | `957ece0` | Exhaustive REQ unit tests (43) and multi-agent stateful fuzzer (37,000 steps) | PASS (47/47 tests, 0 warnings, 100% invariant preservation) |
| Step 6 | 2026-12-09 23:32:18 - 23:35:13 WAT | `e3bf5bc` | Solana account validation and instruction plan adapter plus ADR 0015 wrapper proposal | PASS (53/53 tests, 0 clippy warnings, `programs/` untouched) |
| Step 7 | 2026-12-09 23:36:07 - 23:37:18 WAT | `7b89a3d` | Three-way ledger check, repeatable verification harness, final session sign-off | PASS (`./docs/formal/spending_authority/verify.sh` exit 0, all gates green) |
| Step 8 | 2026-12-10 10:14:22 - 2026-12-10 10:19:50 WAT | `8c25964` | Lean 4 evaluator binary and Rust-vs-Lean differential equivalence gate | PASS (2,596 steps, 818 ok, 1,778 err, 22 distinct errors, 0 mismatches, `verify.sh` exit 0) |
| Sync | 2026-12-10 10:30:53 WAT | `b5545a5` | Merge `main` (`a4923f3`), align ADR 0015 Accepted status, verify workspace | PASS (`verify.sh` + CI Rust checks green against `a4923f3`) |
| RS-10 C1 | 2026-12-10 11:25:13 - 2026-12-10 11:27:01 WAT | `6f04b25` | Lean 4 RS-10 shared-exposure proofs and Swig monotonic counterexample (5 theorems, 31 total) | PASS (`lake build` 27 jobs, 31/31 axioms clean, `verify.sh` exit 0) |
| RS-10 C2 | 2026-12-10 11:28:25 - 2026-12-10 11:30:19 WAT | pending (this commit) | Rust RS-10 parity + Lean differential check and RS-10 / Velon reuse decision memo | PASS (59 Rust targets, 28 RS-10 + 2,596 fuzz diff steps, `verify.sh` exit 0) |

---

## Step 0: Repo Recon and Branch Lock

- **Start time**: `2026-12-08 00:53:42 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-08 00:58:17 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Branch created**: `feat/dake-formal-spending-authority` from `main` (`eeacc14`)
- **Git hooks enabled**: `git config core.hooksPath .claude/hooks/git`
- **Local git identity**: `dake <davidasiadiachi@gmail.com>` (matching existing TSIX commit history)

### Commands Run and Results

1. `gh repo view dakewamama/TSIX --json nameWithOwner,parent,isFork,defaultBranchRef,url && git clone https://github.com/dakewamama/TSIX.git /data/workspace/TSIX`
   - Result: PASS. Fresh clone of `dakewamama/TSIX` (`main` at `eeacc14`), working tree clean.
2. Toolchain version audit:
   - `lean --version`: `Lean (version 4.36.0, x86_64-unknown-linux-gnu, commit 611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9, Release)`
   - `lake --version`: `Lake version 5.0.0-src+611c117 (Lean version 4.36.0)`
   - `elan toolchain list`: `leanprover/lean4:v4.36.0`
   - `rustc --version` (inside repo, pinned by `rust-toolchain.toml` to `1.89.0`): `rustc 1.89.0 (29483883e 2025-08-04)` (host default `1.90.0`; `1.89.0`, `1.95.0-sbpf-solana-v1.57`, `1.97.1`, `solana` also installed in rustup)
   - `cargo --version` (inside repo): `cargo 1.89.0 (c24e10642 2025-06-23)`
   - `cargo fmt --version`: `rustfmt 1.8.0-stable (29483883ee 2025-08-04)`
   - `cargo clippy --version`: `clippy 0.1.89 (29483883ee 2025-08-04)`
   - `anchor --version`: `anchor-cli 0.32.1` (MISMATCH: `mise.toml` and `programs/tsix_agent_payments/Cargo.toml` require `anchor-cli 1.2.2`)
   - `solana --version`: NOT INSTALLED (`mise.toml` requires Agave `solana-cli 3.1.14`)
   - `avm --version`: NOT INSTALLED
   - `mise --version`: NOT INSTALLED
   - `node --version`: `v20.20.2` (`mise.toml` pins `22.14.0`; Node 20 runs repo scripts cleanly)
3. Baseline repo checks:
   - `cargo test -p tsix_common` -> PASS (`1 passed; 0 failed`)
   - `node tools/scripts/check-agents-drift.mjs` -> PASS (`agents:check ok`)
   - `git status`, `git branch -a`, `git log --oneline -n 15`, `gh pr list --state open --limit 20` -> PASS

### Guardrail and Ownership Audit

- **`.github/CODEOWNERS`**:
  - `*` (including `/docs/formal/spending_authority/`): `@dakewamama @alexcsl`
  - `/programs/`, `/crates/`, `/Anchor.toml`: `@rehna-jp @alexcsl` (Jeremy and Alex)
  - `/AGENTS.md`, `/.claude/`, `/contracts/events/`, `/docs/adr/`: `@dakewamama @alexcsl`
- **`programs/tsix_agent_payments/AGENTS.md` and `docs/adr/0008-capstone-program-scope.md`**:
  - Explicitly lock `programs/tsix_agent_payments` to 2 instructions (`register_agent`, `execute_payment`), no updates or closes, and state: "Do not add budgets, sessions, delegation or revocation here; those are platform work."
  - `docs/adr/0015-agent-enforcement-swig-vs-vault.md` (Proposed) tracks Swig vs. custom `tsix_agent_vault` under Jeremy (`RS-01`), with active open PRs `#153` (`spike/RS-01-swig-spending-limits`) and `#154` (`test/RS-09-delegated-payment`).
  - Therefore, `programs/tsix_agent_payments` MUST NOT be mutated.
- **Root `Cargo.toml` workspace**:
  - Uses wildcard `members = ["programs/*", "crates/*", ...]`, so a new crate at `crates/spending_engine/` is picked up automatically with zero edits to root `Cargo.toml` or `crates/tsix_common/`.
  - Note that `/crates/` is CODEOWNERS-gated by `@rehna-jp @alexcsl`, while `/docs/formal/spending_authority/` is owned by `@dakewamama @alexcsl`.
- **`.claude/hooks/commit-msg-check.mjs` and `.claude/hooks/git/commit-msg`**:
  - Enforces Conventional Commits subject (`feat|fix|chore|docs|refactor|test|perf|build|ci|style|revert|spike`, optional scope, max 100 chars).
  - Rejects `Co-Authored-By:` trailers, AI attribution phrases, em dashes, and emojis.
  - Allows custom trailers (`Step:`, `Session-Date:`, `Spec-REQs:`, `Verified-By:`).
- **Existing `docs/formal/`**:
  - Contains `README.md`, `PaymentRetry.tla`/`.cfg`, `LedgerBatch.tla`/`.cfg` (TLA+ models). Adding `docs/formal/spending_authority/` has zero conflict with existing files.
- **`.claude/rules/solana-programs.md` and `.claude/rules/money.md`**:
  - Checked `u64` math everywhere (`overflow-checks = true`), no `unwrap`/`expect`/`panic!` in program code, explicit account constraints, no floats.
  - Note: `.claude/rules/solana-programs.md` requires `token_interface::transfer_checked` for both classic SPL and Token-2022 inside `programs/`, whereas the Capstone 2 Spending Authority spec explicitly requires Legacy SPL Token only (reject Token-2022). Any future on-chain program wrapper must record this decision cleanly via ADR or stay cleanly scoped.

### Open Decisions Before Commit 1

1. Confirm keeping `programs/tsix_agent_payments` completely untouched and scoping our work to `docs/formal/spending_authority/` (Lean 4 model, proofs, spec ledger) + `crates/spending_engine/` (pure Rust accounting kernel + stateful fuzzer), with Commit 6 producing a non-destructive Anchor thin-wrapper integration proposal/adapter rather than mutating `programs/tsix_agent_payments`.
2. Confirm Lean 4 target version: `leanprover/lean4:v4.36.0` (installed locally, zero external Mathlib dependencies so `lake build` is fast and offline-reproducible).
3. Confirm Commit 6 toolchain scope given `anchor-cli 0.32.1` (vs. repo's `1.2.2`) and missing `solana-cli 3.1.14` / `mise` on this host: either deliver Commit 6 as a pure-Rust `spending_engine` Anchor-wrapper adapter module + thin-wrapper diff proposal tested natively via `cargo test`, or install Agave 3.1.14 + Anchor 1.2.2 first.

---

## Step 1: Lean 4 Scaffold and Pure State Model

- **Start time**: `2026-12-08 01:04:30 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-08 01:06:55 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Locked decisions applied**:
  - `programs/tsix_agent_payments` left untouched.
  - Pure Lean 4.36.0 (`leanprover/lean4:v4.36.0`, Lake 5.0.0) with zero external Mathlib dependencies.
  - Finite maps (`grants`, `sessions`, `receipts`) modeled as `List` with canonical PDA key structs (`PolicyKey`, `GrantKey`, `SessionKey`, `ReceiptKey`) for direct `foldl` conservation proofs in Commit 2.
  - Amounts and limits modeled as `Nat` with checked `u64` arithmetic helpers (`checkedAdd`, `checkedSub`, `U64_MAX := 2 ^ 64 - 1`).
  - Timestamps modeled as `Int` (`Timestamp`) with exact boundary checks (`reserveSession`: `expiresAt > now`, `settleSession`: `now < expiresAt`, `closeSession`: `caller == policy.owner || now >= sess.expiresAt`).
  - Revocation semantics: `revokeAgent` sets `grant.active := false` without altering open sessions or reserved counters; `directPay` and `reserveSession` check `grant.active` before receipt or session id uniqueness; `settleSession` and `closeSession` remain callable on `Open` sessions after grant revocation.

### Files Created

- `docs/formal/spending_authority/.gitignore`
- `docs/formal/spending_authority/lean-toolchain`
- `docs/formal/spending_authority/lakefile.toml`
- `docs/formal/spending_authority/lake-manifest.json`
- `docs/formal/spending_authority/SpendingAuthority.lean`
- `docs/formal/spending_authority/SpendingAuthority/Errors.lean`
- `docs/formal/spending_authority/SpendingAuthority/State.lean`
- `docs/formal/spending_authority/SpendingAuthority/Transitions.lean`

### Commands Run and Results

1. `lake build` (in `docs/formal/spending_authority`)
   - Result: PASS (`Build completed successfully (10 jobs).`, 0 errors, 0 warnings).
2. `grep -rnE 'sorry|admit|axiom' docs/formal/spending_authority/SpendingAuthority docs/formal/spending_authority/SpendingAuthority.lean`
   - Result: PASS (`zero sorry/admit/axiom`).

---

## Step 2: Global Invariants, Zero-Sorry Proofs, and Axiom Verdict Gate

- **Start time**: `2026-12-08 13:54:58 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-08 14:13:08 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Pre-proof hardenings applied**:
  - Added `Error.invalidInitialState` and `Error.invalidMint` to `SpendingAuthority/Errors.lean`.
  - Added `mint : Pubkey` parameter and `mint == policy.mint` enforcement to `deposit`, `directPay`, `settleSession`, and `withdrawUnreserved` (matching `grantAgent`), proving wrong-mint rejection inside Lean.
  - Enforced empty initial state (`vaultBalance == 0`, `grants == []`, `sessions == []`, `receipts == []`) in `initializePolicy`, and `policy.isSome` with `checkedAdd` in `strayDeposit`.
  - Derived `LawfulBEq` automatically via `DecidableEq` on all model structs and enums, and wrote transition guards with explicit `match` and `if ... then ... else ...` branches for direct kernel reduction.

### Files Created and Modified

- Modified `docs/formal/spending_authority/SpendingAuthority/Errors.lean`
- Modified `docs/formal/spending_authority/SpendingAuthority/State.lean`
- Modified `docs/formal/spending_authority/SpendingAuthority/Transitions.lean`
- Modified `docs/formal/spending_authority/SpendingAuthority.lean`
- Created `docs/formal/spending_authority/SpendingAuthority/Invariants.lean`
- Created `docs/formal/spending_authority/SpendingAuthority/Proofs.lean`
- Created `docs/formal/spending_authority/SpendingAuthority/Verdict.lean`

### Top-Level Theorems Verified (25 Total)

1. `initialState_wellFormed`
2. `initializePolicy_preserves_wellFormed`
3. `deposit_preserves_wellFormed`
4. `grantAgent_preserves_wellFormed`
5. `directPay_preserves_wellFormed`
6. `reserveSession_preserves_wellFormed`
7. `settleSession_preserves_wellFormed`
8. `revokeAgent_preserves_wellFormed`
9. `closeSession_preserves_wellFormed`
10. `withdrawUnreserved_preserves_wellFormed`
11. `strayDeposit_preserves_wellFormed`
12. `step_preserves_wellFormed`
13. `trace_preserves_wellFormed`
14. `directPay_replay_impossible`
15. `reserveSession_replay_impossible`
16. `revoked_grant_blocks_directPay`
17. `revoked_grant_directPay_returns_grantInactive`
18. `revoked_grant_blocks_reserveSession`
19. `revoked_grant_reserveSession_returns_grantInactive`
20. `revoked_grant_allows_settle_and_close`
21. `terminal_session_immutable`
22. `strayDeposit_preserves_caps`
23. `withdrawUnreserved_preserves_solvency`
24. `non_legacy_spl_rejected`
25. `wrong_mint_rejected`

### Commands Run and Results

1. `lake clean && time lake build` (in `docs/formal/spending_authority`)
   - Result: PASS (`Build completed successfully (16 jobs).`, `real 0m9.759s`, 0 errors, 0 warnings).
2. `grep -rnE '\bsorry\b|\badmit\b|^\s*axiom\b' docs/formal/spending_authority/SpendingAuthority docs/formal/spending_authority/SpendingAuthority.lean`
   - Result: PASS (0 matches).
3. `lake env lean SpendingAuthority/Verdict.lean` axiom gate
   - Result: PASS (all 25 theorems depend only on standard Lean kernel axioms `propext`, `Classical.choice`, `Quot.sound`, or none; 0 `sorryAx`, 0 custom axioms).

---

## Step 3: Non-Vacuity Witness, Proof Ledger, TCB Boundary, and Traceability

- **Start time**: `2026-12-08 14:20:48 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-08 14:27:44 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Deliverables added**:
  - `SpendingAuthority/Witness.lean` proving `lifecycle_trace_non_vacuous` over a concrete 12-step sequence exercising all 10 transitions (`initializePolicy`, `deposit`, `grantAgent`, `directPay`, `reserveSession`, `revokeAgent`, `settleSession` partial capture after revoke, `grantAgent` agent2, `reserveSession` s2, `closeSession` s2 at exact expiry by bystander, `strayDeposit`, `withdrawUnreserved`), reaching `vaultBalance = 300`, `spent = 330`, `reserved = 0`, `WellFormed finalState`.
  - Updated `SpendingAuthority/Verdict.lean` and `SpendingAuthority.lean` to include `lifecycle_trace_non_vacuous` in the `#print axioms` gate (26/26 theorems).
  - `INVARIANTS.md` specifying `WellFormed`, the Trusted Computing Base (TCB), and explicit "What Is Not Promised" boundaries.
  - `PROOFS.md` indexing all 26 theorems with modules, plain English statements, reported axioms, and ADR 0015 consumption guidance.
  - `properties.json` mapping `REQ-01` through `REQ-49` plus `RT-07` (50 entries) to verification layers, exact Lean theorem names, and planned Rust targets.
  - `check_ledger.mjs` cross-checking `properties.json` coverage, layer honesty, `Proofs.lean`/`Witness.lean` declarations, and `Verdict.lean` axiom checks.

### Files Created and Modified

- Created `docs/formal/spending_authority/SpendingAuthority/Witness.lean`
- Modified `docs/formal/spending_authority/SpendingAuthority/Verdict.lean`
- Modified `docs/formal/spending_authority/SpendingAuthority.lean`
- Created `docs/formal/spending_authority/INVARIANTS.md`
- Created `docs/formal/spending_authority/PROOFS.md`
- Created `docs/formal/spending_authority/properties.json`
- Created `docs/formal/spending_authority/check_ledger.mjs`

### Commands Run and Results

1. `lake build` (in `docs/formal/spending_authority`)
   - Result: PASS (`Build completed successfully (18 jobs).`, 0 errors, 0 warnings).
2. `lake env lean SpendingAuthority/Verdict.lean` axiom gate
   - Result: PASS (26/26 theorems checked, 0 `sorryAx`, 0 custom axioms, 0 `trustCompiler`/`ofReduceBool`).
3. `node check_ledger.mjs` (in `docs/formal/spending_authority`)
   - Result: PASS (`50/50 entries verified`: `lean_proven: 45`, `solana_wrapper_tcb (total): 20`, `solana_wrapper_tcb (only): 5`, `lean_proven + solana_wrapper_tcb (joint): 15`, `rust_engine_unit: 44`, `rust_stateful_fuzz: 28`, `unique Lean theorems referenced: 26/26`).

---

## Step 4: Pure Rust Accounting Kernel (`crates/spending_engine/`)

- **Start time**: `2026-12-09 23:26:10 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-09 23:27:53 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Design notes**:
  - Zero external dependencies (`[dependencies]` empty); `#![forbid(unsafe_code)]`; zero `unwrap`/`expect`/`panic!` in library code; checked `u64` arithmetic everywhere.
  - Auto-included by root `Cargo.toml` wildcard `members = ["programs/*", "crates/*", ...]` with zero edits to root `Cargo.toml`, `crates/tsix_common/`, or `programs/tsix_agent_payments/`.
  - 1:1 mirror of `Errors.lean` (25 error variants), `State.lean` (all 4 account types, canonical PDA key tuples, checked helpers, `WorldState::check_well_formed`), `Transitions.lean` (all 10 total transitions, exact check ordering and expiry boundaries), and `Witness.lean` (`witness_trace_matches_lean_non_vacuity_proof`).

### Files Created

- `crates/spending_engine/Cargo.toml`
- `crates/spending_engine/src/lib.rs`
- `crates/spending_engine/src/errors.rs`
- `crates/spending_engine/src/state.rs`
- `crates/spending_engine/src/transitions.rs`

### Commands Run and Results

1. `cargo fmt --all -- --check` -> PASS (0 diffs).
2. `cargo clippy -p spending_engine --all-targets -- -D warnings` -> PASS (0 warnings, 0 errors).
3. `cargo test -p spending_engine` -> PASS (`1 passed; 0 failed`, verifying exact parity with Lean `Witness.lean` trace).
4. `cargo test -p tsix_common` -> PASS (`1 passed; 0 failed`).

---

## Step 5: Exhaustive REQ Unit Tests and Stateful Fuzzer

- **Start time**: `2026-12-09 23:28:59 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-09 23:31:25 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Test coverage added**:
  - `crates/spending_engine/tests/requirements.rs`: 43 dedicated requirement tests covering `REQ-01` through `REQ-41`, `REQ-43`, and `RT-07`, verifying every success path, named refusal error, precondition ordering (`GrantInactive` before receipt/session replay, `SessionNotOpen` before auth on `close_session`), exact `expires_at` partition, `u64::MAX` boundaries, and stray-deposit cap isolation.
  - `crates/spending_engine/tests/stateful_fuzz.rs`: 3 randomized stateful fuzz tests executing 37,000 adversarial steps total (`req_42_stateful_fuzz_preserves_all_six_global_invariants`: 64 seeds x 500 steps = 32,000 transitions with 9,333 accepted across all 10 instruction kinds; `stateful_fuzz_u64_max_boundary_stress`: 2,000 steps; `stateful_fuzz_rt_07_heavy_stray_deposits`: 3,000 steps), asserting all 6 global invariants plus immutability and monotonicity after every step.

### Files Created

- `crates/spending_engine/tests/requirements.rs`
- `crates/spending_engine/tests/stateful_fuzz.rs`

### Commands Run and Results

1. `cargo fmt --all -- --check` -> PASS (0 diffs).
2. `cargo clippy -p spending_engine --all-targets -- -D warnings` -> PASS (0 warnings, 0 errors).
3. `cargo test -p spending_engine -- --nocapture` -> PASS (47 passed, 0 failed: 1 lib unit test + 43 REQ tests + 3 stateful fuzz tests covering 37,000 randomized transitions).

---

## Step 6: Solana Account Validation Adapter and ADR 0015 Wrapper Proposal

- **Start time**: `2026-12-09 23:32:18 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-09 23:35:13 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Locked ownership and toolchain discipline honored**:
  - `programs/tsix_agent_payments/`, `Anchor.toml`, and `clients/` remain untouched.
  - Added zero-dependency `crates/spending_engine/src/solana_adapter.rs` encoding exact base58-decoded `LEGACY_SPL_TOKEN_PROGRAM_ID` (`TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA`) and `TOKEN_2022_PROGRAM_ID`, exact SHA-256 Anchor 8-byte discriminators, exact Borsh `InitSpace` sizes (138, 130, 74, 89 bytes), canonical PDA seed specs, signer/owner/discriminator/vault/duplicate-account/rent checks, SPL `transfer_checked` CPI plans, structured `ProtocolEvent`s, and atomic CPI rollback semantics across all 9 instructions.
  - Added `crates/spending_engine/tests/adapter_tcb.rs` covering `REQ-44` through `REQ-49` (completing 50/50 `rust_target` coverage from `properties.json`).
  - Added `docs/formal/spending_authority/ANCHOR_WRAPPER_PROPOSAL.md` tying the non-destructive Anchor 1.2.2 thin-wrapper blueprint directly to `docs/adr/0015-agent-enforcement-swig-vs-vault.md`.

### Files Created and Modified

- Created `crates/spending_engine/src/solana_adapter.rs`
- Modified `crates/spending_engine/src/lib.rs`
- Created `crates/spending_engine/tests/adapter_tcb.rs`
- Created `docs/formal/spending_authority/ANCHOR_WRAPPER_PROPOSAL.md`

### Commands Run and Results

1. `cargo fmt --all -- --check` -> PASS (0 diffs).
2. `cargo clippy -p spending_engine --all-targets -- -D warnings` -> PASS (0 warnings, 0 errors).
3. `cargo test -p spending_engine` -> PASS (53 passed, 0 failed: 1 lib + 6 adapter TCB + 43 REQ + 3 stateful fuzz).
4. `cargo test -p tsix_common` -> PASS (1 passed, 0 failed).

---

## Step 7: Final Verification Harness and Session Sign-Off

- **Start time**: `2026-12-09 23:36:07 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-09 23:37:18 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Deliverables added**:
  - Upgraded `docs/formal/spending_authority/check_ledger.mjs` to enforce three-way traceability across `properties.json` (50/50 entries), `Proofs.lean`/`Witness.lean`/`Verdict.lean` (26/26 unique Lean theorems), and `crates/spending_engine/tests/` (50/50 matching `#[test]` Rust functions).
  - Added cross-platform verification runner `docs/formal/spending_authority/verify.mjs` (Node.js, zero external deps) and shell entrypoint `docs/formal/spending_authority/verify.sh` executing Lean build + zero-sorry scan + `#print axioms` gate + three-way ledger check + `cargo fmt` + `cargo clippy -D warnings` + `cargo test -p spending_engine` (53 tests including 37,000 stateful fuzz steps) + `cargo test -p tsix_common` + `programs/` untouched boundary check + `AGENTS` drift check + style hygiene scan + branch commit message audit.

### Files Created and Modified

- Modified `docs/formal/spending_authority/check_ledger.mjs`
- Created `docs/formal/spending_authority/verify.mjs`
- Created `docs/formal/spending_authority/verify.sh`
- Modified `docs/formal/spending_authority/SESSION_LOG.md`

### Final Verification Sign-Off

- Single command: `node docs/formal/spending_authority/verify.mjs` (or `./docs/formal/spending_authority/verify.sh`)
- Result: PASS (exit code 0, all 4 stages passed):
  - Lean 4.36.0 (`lake build`): 18 jobs, 0 errors, 0 warnings, 0 `sorry`/`admit`/`axiom`.
  - `#print axioms` gate (`Verdict.lean`): 26/26 top-level theorems depend only on standard Lean kernel axioms (`propext`, `Classical.choice`, `Quot.sound`, or none).
  - Traceability ledger (`check_ledger.mjs`): 50/50 entries (`REQ-01`..`REQ-49` + `RT-07`), 45 `lean_proven`, 5 `solana_wrapper_tcb`-only, 26/26 Lean theorems referenced, 50/50 Rust tests matched.
  - Rust 1.89.0 (`crates/spending_engine`): `cargo fmt --check` PASS, `cargo clippy --all-targets -- -D warnings` PASS, `cargo test` 53/53 PASS (1 witness parity + 43 REQ + 6 adapter TCB + 3 stateful fuzz suites totaling 37,000 adversarial steps).
  - Ownership boundary: `git diff main -- programs/` empty (`programs/tsix_agent_payments` untouched).
  - Repo guardrails: `agents:check ok`, style hygiene 0 violations, all branch commit messages PASS `.claude/hooks/commit-msg-check.mjs`.

---

## Step 8: Lean vs Rust Differential Equivalence Gate

- **Start time**: `2026-12-10 10:14:22 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-10 10:19:50 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Deliverables added**:
  - `docs/formal/spending_authority/SpendingAuthority/EvalMain.lean` and `spending_authority_eval` `lean_exe` target in `docs/formal/spending_authority/lakefile.toml`: deterministic whitespace-separated ASCII stdin/stdout evaluator executing `Transitions.step` directly and emitting canonical `OK <state summary>` or `ERR <RustErrorVariant>` lines.
  - `crates/spending_engine/tests/differential_lean.rs`: zero-dependency Rust differential test driven by `SPENDING_AUTHORITY_LEAN_BIN`. Prints a clean skip notice and exits 0 when unset (keeping Rust CI without Lean green). When set, spawns `spending_authority_eval` once and runs 2,596 deterministic steps across 22 resets (targeted edge suite plus 20 seeded adversarial multi-agent runs), asserting exact step-by-step match on every `OK` summary and every `ERR` variant across all 10 instruction kinds and all 22 Rust-reachable error constructors.
  - Updated `docs/formal/spending_authority/verify.mjs` (invoked by `verify.sh`) to build `spending_authority_eval`, run `cargo test -p spending_engine` once without `SPENDING_AUTHORITY_LEAN_BIN` (verifying CI safety), and then run `differential_lean` with `SPENDING_AUTHORITY_LEAN_BIN` set while failing if it skips.
  - Updated `docs/formal/spending_authority/PROOFS.md` to document the Lean-vs-Rust differential equivalence gate.

### Files Created and Modified

- Modified `docs/formal/spending_authority/lakefile.toml`
- Created `docs/formal/spending_authority/SpendingAuthority/EvalMain.lean`
- Created `crates/spending_engine/tests/differential_lean.rs`
- Modified `docs/formal/spending_authority/verify.mjs`
- Modified `docs/formal/spending_authority/PROOFS.md`
- Modified `docs/formal/spending_authority/SESSION_LOG.md`

### Commands Run and Results

1. `./docs/formal/spending_authority/verify.sh` -> PASS (exit code 0):
   - Lean 4.36.0 (`lake build` + `lake build spending_authority_eval`): 25 jobs, 0 errors, 0 warnings, 9 Lean source files scanned (0 `sorry`/`admit`/`axiom`).
   - `#print axioms` gate (`Verdict.lean`): 26/26 top-level theorems depend only on standard Lean kernel axioms.
   - Traceability ledger (`check_ledger.mjs`): 50/50 entries (`REQ-01`..`REQ-49` + `RT-07`), 26/26 Lean theorems, 50/50 Rust tests matched.
   - `cargo fmt --all -- --check`: PASS.
   - `cargo clippy -p spending_engine --all-targets -- -D warnings`: PASS.
   - `cargo test -p spending_engine` (without `SPENDING_AUTHORITY_LEAN_BIN`): PASS (54 test targets: 53 executed + 1 clean CI skip; 37,000 stateful fuzz steps).
   - `SPENDING_AUTHORITY_LEAN_BIN=... cargo test -p spending_engine --test differential_lean -- --nocapture`: PASS (`steps=2596, ok=818, err=1778, distinct_errs=22, resets=22, kind_ok=[22, 168, 73, 35, 25, 6, 135, 14, 120, 220]`, executed strictly, 0 mismatches).
   - `cargo test -p tsix_common`: PASS (1/1).
   - Ownership boundary (`git diff main -- programs/`): empty.
   - Guardrails: `agents:check ok`, style hygiene 0 violations, all branch commits PASS `.claude/hooks/commit-msg-check.mjs`.

---

## Main Branch Sync (`a4923f3`) and ADR 0015 Alignment

- **Timestamp**: `2026-12-10 10:30:53 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Upstream sync**: Fast-forwarded `main` from `eeacc14` to `a4923f3` and merged cleanly into `feat/dake-formal-spending-authority` with zero conflicts (`Cargo.lock` auto-merged, preserving only the 4-line `spending_engine` package stanza relative to `main`).
- **ADR 0015 alignment**: Updated `ANCHOR_WRAPPER_PROPOSAL.md` and `PROOFS.md` to reflect that `docs/adr/0015-agent-enforcement-swig-vs-vault.md` moved to `Accepted` on `2026-12-10` (Swig adopted for Phase 2 MVP via `AC-03`, with `tsix_agent_vault` deferred behind `RS-10` shared-exposure testing and `AC-09`).
- **Cross-PR hygiene**: Left `docs/formal/README.md`, `programs/tsix_agent_payments/`, and `programs/tsix_payments/` untouched to preserve zero conflicts with `main` and open PRs `#189` and `#191`.

---

## Stacked Branch `feat/dake-rs10-shared-exposure-proofs`

### RS-10 Commit 1: Lean 4 Shared Exposure Proofs and Swig Counterexample

- **Start time**: `2026-12-10 11:25:13 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-10 11:27:01 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Step 0 Velon recon**: Inspected `/data/workspace/velon` read-only (`README.md`, `arm/src/lib.rs`, `sdk/docs/research/REUSE_BOUNDARIES.md`, `sdk/src/squads.rs`, `runtime/docs/research/SBPF_EXECUTION_IDENTITY.md`, `app/src/control.ts`) without copying Velon into TSIX.
- **Deliverables added**:
  - `docs/formal/spending_authority/SpendingAuthority/RS10SharedExposure.lean`: proves `rs10_scenario1_direct_then_reserve_refused`, `rs10_scenario2_reserve_then_direct_refused`, `rs10_scenario3_partial_settle_releases_budget`, `swig_monotonic_limit_burns_unspent_refund`, and `spending_authority_strictly_dominates_swig_on_rs10`.
  - Updated `SpendingAuthority.lean`, `SpendingAuthority/Verdict.lean` (31 audited theorems), `verify.mjs`, `PROOFS.md`, and `SESSION_LOG.md`.
- **Commands run and results**:
  - `lake build && lake env lean SpendingAuthority/Verdict.lean` -> PASS (27 jobs, 0 errors, 0 warnings, 31/31 theorems depend only on standard Lean kernel axioms or none; `swig_monotonic_limit_burns_unspent_refund` uses zero axioms).
  - `./docs/formal/spending_authority/verify.sh` -> PASS (exit 0).

### RS-10 Commit 2: Rust RS-10 Parity, Differential Oracle Check, and Velon Bridge Memo

- **Start time**: `2026-12-10 11:28:25 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **End time**: `2026-12-10 11:30:19 WAT` (via `TZ=WAT-1 date "+%Y-%m-%d %H:%M:%S %Z"`)
- **Deliverables added**:
  - `crates/spending_engine/tests/rs10_shared_exposure.rs`: 5 Rust tests covering RS-10 Scenarios 1 through 3, multi-agent shared-budget contention across oversubscribed grants with revocation and expiry release, and strict step-by-step Lean differential execution (`rs10_differential_against_lean_oracle`: 28 steps, 24 ok, 4 err, 4 resets, 0 mismatches; skips cleanly when `SPENDING_AUTHORITY_LEAN_BIN` is unset).
  - `docs/formal/spending_authority/RS10_DECISION_NOTE.md`: engineering memo tying Issue #42 (`RS-10`), Issue #44 (`RS-12`), Accepted ADR 0015, and read-only Velon reuse boundaries (ARM `0.1`, Squads/SPL adapter semantics, Cataloger sBPF execution identity, and Console action protocol).
  - Updated `docs/formal/spending_authority/verify.mjs` to enforce strict RS-10 differential execution alongside the 2,596-step adversarial differential suite.
- **Commands run and results**:
  - `./docs/formal/spending_authority/verify.sh` -> PASS (exit 0: 31/31 Lean theorems, 10 Lean files with 0 `sorry`/`admit`/`axiom`, 50/50 ledger entries, `cargo fmt` PASS, `clippy -D warnings` PASS, 59 Rust test targets in CI mode + strict 2,596-step general differential + strict 28-step RS-10 differential, `programs/` untouched, `agents:check ok`, 34 files style hygiene 0 violations, all branch commits valid).
