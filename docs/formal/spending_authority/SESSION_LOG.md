# Spending Authority Verification Provenance

This directory holds the Lean 4 formal model, machine-checked safety proofs, RS-10 shared-exposure proofs, traceability ledger, and verification runner for the Shared Stablecoin Spending Authority design (governed by `docs/adr/0015-agent-enforcement-swig-vs-vault.md` and `docs/adr/0050-lean-formal-proofs.md`).

## Pinned Toolchains and Dependencies

| Component | Pin / Constraint | Source |
|---|---|---|
| Lean 4 and Lake | `leanprover/lean4:v4.36.0` (Lake 5.0.0), zero Mathlib or external Lake packages | `lean-toolchain`, `lakefile.toml` |
| Rust accounting kernel | `1.89.0`, zero external crate dependencies (`[dependencies]` empty), `#![forbid(unsafe_code)]` | `rust-toolchain.toml`, `crates/spending_engine/Cargo.toml` |
| Verification scripts | Node.js built-ins only (zero npm packages) | `verify.mjs`, `check_ledger.mjs` |

## Audited Artifact Inventory

- **Lean 4 proofs (`SpendingAuthority/`)**: 10 Lean source files, zero `sorry`, zero `admit`, zero custom `axiom`, zero `native_decide`/`trustCompiler`. `SpendingAuthority/Verdict.lean` audits all 32 top-level theorems (25 inductive and security proofs in `Proofs.lean`, 1 end-to-end non-vacuity witness in `Witness.lean`, and 6 `RS-10` shared-exposure and source-level Swig model theorems in `RS10SharedExposure.lean`), depending only on standard Lean kernel axioms (`propext`, `Classical.choice`, `Quot.sound`) or none.
- **Traceability ledger (`properties.json`, `check_ledger.mjs`)**: 56 Spending Authority entries (`REQ-01` through `REQ-49`, `RT-07`, and `RS-10-01` through `RS-10-06`) referencing all 32/32 audited Lean theorems and matching 56/56 Rust tests in `crates/spending_engine/tests/`, plus 21 `agent_control_invariants` (`AC-INV-01` through `AC-INV-21`) matched to `services/agent-control/` Rust tests and `docs/formal/PolicyMirror.tla`.
- **Rust accounting kernel and test suites (`crates/spending_engine/`)**: 1:1 structural mirror of `Transitions.lean`, Solana account validation adapter (`src/solana_adapter.rs`), and 61 test targets total (1 Lean witness parity test, 43 REQ tests, 6 adapter TCB tests, 6 RS-10 unit/contention/Swig-model tests, 3 stateful multi-agent fuzz suites totaling 37,000 randomized steps, and 2 differential test targets driven against `spending_authority_eval` totaling 2,596 general adversarial steps across all 22 Rust-reachable error variants plus 28 RS-10 scenario steps, zero mismatches). Differential tests skip cleanly when `SPENDING_AUTHORITY_LEAN_BIN` is unset so standard Rust CI stays green without Lean installed.
- **Trusted Computing Base and scope**: documented in `INVARIANTS.md`, `PROOFS.md`, `RS10_DECISION_NOTE.md`, `ANCHOR_WRAPPER_PROPOSAL.md`, and `docs/adr/0050-lean-formal-proofs.md`. On-chain program directories (`programs/tsix_agent_payments/` and `programs/tsix_payments/`) remain untouched.

## Repeatable Local Verification

Run from the repository root with Lean `v4.36.0`, Rust `1.89.0`, and Node.js installed:

```sh
./docs/formal/spending_authority/verify.sh
```

`verify.sh` invokes `verify.mjs`, which runs `lake build`, builds `spending_authority_eval`, scans Lean sources for forbidden declarations, checks all 32 `#print axioms` outputs in `Verdict.lean`, runs `check_ledger.mjs`, runs `cargo fmt -p spending_engine -- --check`, `cargo clippy -- -D warnings`, CI-mode `cargo test -p spending_engine`, strict Lean-vs-Rust differential tests (`differential_lean` and `rs10_shared_exposure`), `cargo test -p tsix_common`, `git diff $(git merge-base origin/main HEAD) -- programs/`, `check-agents-drift.mjs`, style hygiene checks, and `.claude/hooks/commit-msg-check.mjs` across all commits since the merge-base.
