# Spending Authority Formal Invariants and Trust Boundaries

This document specifies the formal safety model for the Shared Stablecoin Spending Authority protocol (Turbin3 Capstone Deliverable 2) proven in Lean 4 under `docs/formal/spending_authority/SpendingAuthority/`.

## Scope of the Formal Model

The Lean 4 model represents one organization spending policy, its legacy SPL token vault balance, and the finite collections of `Grant`, `Session`, and `PaymentReceipt` accounts as `WorldState`. All 9 protocol instructions (`initializePolicy`, `deposit`, `grantAgent`, `directPay`, `reserveSession`, `settleSession`, `revokeAgent`, `closeSession`, `withdrawUnreserved`) plus the adversarial external environment step `strayDeposit` are modeled as total deterministic functions `WorldState -> Except Error WorldState`.

Finite maps (`grants`, `sessions`, `receipts`) are modeled as lists keyed by canonical PDA seed tuples (`PolicyKey`, `GrantKey`, `SessionKey`, `ReceiptKey`). Token amounts and limits are modeled as `Nat` guarded by checked `u64` bounds (`U64_MAX = 2^64 - 1`). Timestamps are modeled as `Int` matching Solana `i64` unix timestamps.

## Global WellFormed Predicate

`WellFormed s` holds in two disjoint regimes:

1. **Uninitialized state (`s.policy = none`)**:
   - `s.vaultBalance = 0`, `s.grants = []`, `s.sessions = []`, `s.receipts = []`.
   - Only `initializePolicy` can leave this state. All other transitions return `Error.policyNotInitialized`.
2. **Initialized state (`s.policy = some p`)**:
   - `InitializedWellFormed s p` holds, comprising the following six invariant families.

### 1. Bounds (`inv_bounds`)

- `s.vaultBalance <= U64_MAX`.
- `PolicyBounds p`: `p.policyId <= U64_MAX`, `0 < p.lifetimeLimit <= U64_MAX`, `p.spent <= U64_MAX`, `p.reserved <= U64_MAX`, `p.version = 1`, `p.bump <= 255`.
- For every `g` in `s.grants`: `0 < g.lifetimeLimit <= U64_MAX`, `g.spent <= U64_MAX`, `g.reserved <= U64_MAX`, `g.bump <= 255`.
- For every `sess` in `s.sessions`: `sess.sessionId <= U64_MAX`, `0 < sess.maximum <= U64_MAX`, `sess.settledAmount <= U64_MAX`, `sess.bump <= 255`, `sess.settledAmount = 0` when `status` is `Open` or `Closed`, and `0 < sess.settledAmount <= sess.maximum` when `status` is `Settled`.
- For every `r` in `s.receipts`: `r.paymentId <= U64_MAX`, `0 < r.amount <= U64_MAX`, `r.bump <= 255`.

### 2. Relational Integrity and Key Uniqueness (`inv_relational`)

- `KeysUnique Grant.key s.grants`: at most one grant exists per `(policy, agent)`.
- Every grant belongs to the active policy (`g.policy = p.key`) and pins a recipient distinct from the vault (`g.recipientTokenAccount != p.vault`), preventing vault self-transfer accounting drift.
- `KeysUnique Session.key s.sessions`: at most one session exists per `(grant, sessionId)`.
- Every session references an existing grant in `s.grants`.
- `KeysUnique PaymentReceipt.key s.receipts`: at most one receipt exists per `(grant, paymentId)`.
- Every receipt references an existing grant in `s.grants`.

### 3. Organization Lifetime Cap (`inv_org_cap`)

- `p.spent + p.reserved <= p.lifetimeLimit`.
- Combined spending and active reservations across all agents can never exceed the immutable organization lifetime limit, even when individual grant limits are oversubscribed (`sum(g.lifetimeLimit) > p.lifetimeLimit`) or when stray deposits inflate `vaultBalance`.

### 4. Per-Grant Lifetime Cap (`inv_grant_cap`)

- For every grant `g` in `s.grants`, `g.spent + g.reserved <= g.lifetimeLimit`.
- Checked subtraction against remaining capacity (`lifetimeLimit - (spent + reserved)`) ensures capacity refusals return `orgLimitExceeded` or `grantLimitExceeded` cleanly even near `U64_MAX`.

### 5. Accounting Conservation (`inv_conservation`)

- `sumGrantSpent s.grants = p.spent`.
- `sumGrantReserved s.grants = p.reserved`.
- For every grant `g` in `s.grants`, `sumOpenSessionsForGrant g.key s.sessions = g.reserved`.

### 6. Vault Solvency (`inv_solvency`)

- `p.reserved <= s.vaultBalance`.
- Unreserved liquidity `s.vaultBalance - p.reserved` is the strict upper bound on `directPay`, `reserveSession`, and `withdrawUnreserved`. Partial settlement (`amount <= sess.maximum`) reduces `p.reserved` by `sess.maximum` and `s.vaultBalance` by `amount`, preserving solvency strictly.

## Behavioral Security Guarantees Beyond WellFormed

- **Terminal session monotonicity**: `SessionStatus` transitions strictly `Open -> Settled` or `Open -> Closed`. Once terminal, no instruction can mutate a session, and both `settleSession` and `closeSession` fail on it.
- **Exact expiry boundary partition**: `reserveSession` requires `expiresAt > now`; `settleSession` requires `now < expiresAt`; `closeSession` allows `policy.owner` at any time and allows any caller when `now >= expiresAt`. There is no overlap and no dead zone at `now == expiresAt`.
- **Revocation discipline**: `revokeAgent` sets `grant.active = false` idempotently without modifying open sessions or reserved counters. `directPay` and `reserveSession` check `grant.active` strictly before receipt or session id uniqueness checks and fail with `Error.grantInactive`. In-flight `Open` sessions remain settleable (before `expiresAt`) and closeable after revocation.
- **Replay protection**: Existing `(grant, paymentId)` receipts permanently block `directPay`, and existing `(grant, sessionId)` sessions permanently block `reserveSession`.
- **Legacy SPL and mint pinning**: Any `tokenProgram != .legacySpl` is rejected across all 6 token-aware instructions; any `mint != policy.mint` is rejected across all 5 post-initialization token instructions.

## Trusted Computing Base (TCB)

The Lean 4 proofs establish properties of the abstract state machine only. End-to-end on-chain security relies on the following components outside the Lean kernel:

1. **Solana runtime and SBPF loader**: transaction atomicity, rollback of state mutations on instruction or CPI error, signer signature verification, account ownership enforcement, and duplicate mutable account rejection.
2. **Anchor account validation layer**: 8-byte account discriminators, Borsh serialization and deserialization, `InitSpace` sizing, PDA seed derivation (`find_program_address`), and canonical bump checks.
3. **Legacy SPL Token program**: faithful execution of `transfer_checked` under `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA`, balance updates, and rejection of `u64` balance overflow.
4. **Validator Clock sysvar**: availability and accuracy of `Clock::get()?.unix_timestamp`. Safety invariants hold even under arbitrary clock skew, but timely permissionless expiry cleanup requires validator clocks to advance.
5. **Key custody**: physical and operational security of owner and agent private keys.
6. **Lean-to-Rust correspondence**: the pure Rust accounting engine in `crates/spending_engine/` is a structural 1:1 mirror validated by unit tests, randomized stateful fuzzing, and step-by-step differential tests against the compiled Lean evaluator (`spending_authority_eval`), not mechanically extracted via Charon or Aeneas.
7. **Off-chain RPC and indexing infrastructure**: transaction submission, confirmation tracking, and audit indexing.

## What Is Not Promised

- **Liveness against network faults**: the proofs do not guarantee transaction inclusion during validator halts, congestion, or denial-of-service conditions.
- **SOL rent and fee funding**: callers (owners, agents, or crankers closing expired sessions) must supply SOL for transaction fees and rent-exempt PDA creation.
- **Token-2022 compatibility**: Token-2022 mints, transfer hooks, transfer fees, and permanent delegates are explicitly rejected by protocol design.
- **Off-chain commercial delivery**: on-chain settlement proves token movement to the pinned recipient token account, not off-chain fulfillment of goods or services.
- **Protection against compromised active keys within policy bounds**: a compromised active agent key can still spend up to its remaining grant and policy limits to its pinned recipient until revoked, and a compromised owner key has full policy owner authority.

## Agent Control Policy and Budget Invariants

`properties.json` lists 21 Agent Control invariants (`AC-INV-01` to `AC-INV-21`) under `agent_control_invariants`. They cover the Swig-side budget read path in `services/agent-control/`: the policy mirror, the Swig account decoder, the Solana RPC reader, the budget endpoint and the transaction inspector. `check_ledger.mjs` fails when a referenced Rust test is not a `#[test]` or `#[tokio::test]` function in the named file, or when a referenced TLA+ name is not defined in `docs/formal/<module>.tla`.

Status values:

- `rust_tested_tla_modeled` (6 entries): enforced in Rust, covered by named tests, and mapped to an action or property of `docs/formal/PolicyMirror.tla` checked by TLC.
- `rust_tested` (15 entries): enforced in Rust and covered by named tests, with no TLA+ counterpart. The model is single-account and has no authorize action, capacity bound, finalized-commitment filter or HTTP layer.

None of these invariants has a Lean theorem, and `lean_theorems` is required to be empty for them. A TLC model or a Rust test is not a proof over unbounded state: the TLA+ checks cover the finite instance in `PolicyMirror.cfg` and the Rust tests cover the cases they name.

Relation to the shared-budget model: the mirror's `available` and `committed` amounts (`AC-INV-08`, `AC-INV-13`) are the Swig-side view of one budget. In the source-level RS-10 models (`RS10_DECISION_NOTE.md`), Swig `TokenLimit` is monotonic and does not release unspent refunds from a payment channel (`swig_monotonic_limit_burns_unspent_refund`), and `TokenRecurringLimit` exhibits the same refusal within a single slot window before refilling when `slot - lastReset > window` (`swig_recurring_limit_within_window_and_refill`). Empirical Surfpool evidence (`docs/research/rs-10-shared-exposure.md`) separately observed the `TokenLimit` refund refusal and manual `AuthorizationLock` semantics on the deployed devnet bytecode. The per-mint limit therefore can understate headroom after an in-window refund, is computed with checked subtraction, and never exceeds `available - committed`. An active Swig authorization lock fails closed (`AC-INV-11`), which remains the safe default in `agent-control`. The Spending Authority state machine proven in Lean does not model the Swig counters, so this link is documentary and not a refinement proof.
