# Spending Authority Formal Verification Session Log

Repository: `dakewamama/TSIX`
Branch: `feat/dake-formal-spending-authority`
Base commit: `eeacc14` (`Merge pull request #146 from dakewamama/feat/PC-06-postgres-ledger`)
Scope: Turbin3 Capstone Deliverable 2, Shared Stablecoin Spending Authority (formal-first Lean 4 model, zero-sorry proofs, pure Rust accounting kernel, stateful fuzzing, and bounded integration).

## Summary Table

| Step | Date (WAT) | Commit | Scope | Verification Status |
|---|---|---|---|---|
| Step 0 | 2026-12-08 00:53:42 - 00:58:17 WAT | `ad21200` | Repo recon, branch lock, hook setup, toolchain audit | PASS (paused for ownership and toolchain sync) |
| Step 1 | 2026-12-08 01:04:30 - 01:06:55 WAT | pending (this commit) | Lean 4 scaffold, state model, and 10 total transition functions | PASS (`lake build` 10 jobs, 0 warnings, 0 errors) |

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
