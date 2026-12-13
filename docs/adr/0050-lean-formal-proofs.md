# 0050. Lean 4 for machine-checked spending authority proofs

- Status: Proposed
- Date: 2026-12-10
- Deciders: Dake, Alex, Jeremy
- Owner: Dake
- Supersedes: none

## Context

The Shared Stablecoin Spending Authority protocol (`docs/formal/spending_authority/`) states safety invariants for the organization and grant caps, accounting conservation and vault solvency (`INVARIANTS.md`). The TLC models under `docs/formal/*.tla` check small finite instances of coordination protocols (policy mirror, reconciliation, outbox order) but do not cover unbounded `u64` arithmetic or the instruction state machine. `docs/formal/spending_authority/` already carries Lean 4 sources, a toolchain pin and a verification script (PRs #192 and #195). AGENTS.md requires an ADR before a new external tool is introduced, so this ADR records the decision and its limits.

## Decision

Use Lean 4 as the proof assistant for the spending authority state machine:

- The toolchain is pinned in `docs/formal/spending_authority/lean-toolchain` (`leanprover/lean4:v4.36.0`) and built with Lake from `lakefile.toml`. The project uses no Mathlib and no other Lake packages, so the proofs depend only on the Lean core library and the standard kernel axioms audited by `SpendingAuthority/Verdict.lean`.
- Proofs live under `docs/formal/spending_authority/SpendingAuthority/`. No Lean source goes into `programs/`, `services/` or `crates/`.
- The `spending_engine` crate (`crates/spending_engine/`) is a zero-dependency Rust mirror of the Lean model, checked against the compiled Lean evaluator binary (`spending_authority_eval`) by step-by-step differential tests (`differential_lean.rs` and `rs10_shared_exposure.rs`), requirement unit tests, and stateful fuzzing. It is a structural mirror, not extracted code, so the correspondence is tested and not proven.
- `docs/formal/spending_authority/properties.json` is the traceability ledger, and `check_ledger.mjs` fails when a referenced theorem, test or TLA+ definition does not exist.
- CI does not run Lean yet. Verification is local through `node docs/formal/spending_authority/verify.mjs`, which needs the pinned toolchain. Adding a Lean CI job needs its own follow-up and toolchain caching decision.
- Lean and TLC cover different questions. TLC models (`docs/formal/*.tla`) check bounded concurrency and ordering protocols. Lean proves unbounded arithmetic and state machine invariants. A property is claimed by the layer that checks it, and the ledger records which layer that is. A TLC model or a Rust test is never reported as a Lean proof.

## Alternatives considered

- Coq or Isabelle: comparable power, but no team experience and a heavier toolchain pin for the same result.
- Lean 4 with Mathlib: richer tactic library, but a multi-gigabyte dependency and slower builds for proofs that need only natural-number arithmetic and list lemmas.
- Extend TLC only: cannot cover unbounded `u64` bounds or the full instruction set without state-space truncation.
- Rust property tests only: find counterexamples but do not establish the invariants for all states.

## Consequences

- Positive: the core accounting invariants carry a machine-checked proof with an audited axiom list, and the differential oracle ties the Rust kernel to the model.
- Negative: contributors who change the model need the pinned Lean toolchain locally, and nothing in CI stops a proof from breaking until the Lean job exists. The Lean-to-Rust correspondence and the Solana wrapper stay in the trusted computing base listed in `INVARIANTS.md`.
- Follow-up: a CI job for `verify.mjs` with a cached toolchain, and a decision on mechanical extraction versus the current structural mirror.

## References

- `docs/formal/spending_authority/INVARIANTS.md`, `PROOFS.md`, `RS10_DECISION_NOTE.md`
- `docs/formal/README.md`
- [ADR 0015](0015-agent-enforcement-swig-vs-vault.md)
- [ADR 0047](0047-payment-channels-metered-sessions.md)
