# Anchor Thin-Wrapper Integration Proposal (Tied to ADR 0015)

This document defines the exact non-destructive Anchor 1.2.2 thin-wrapper blueprint that binds `crates/spending_engine/` to Solana on-chain accounts, PDA constraints, Clock sysvar reads, and legacy SPL Token CPIs.

## Ownership and Non-Destructive Scope

- `programs/tsix_agent_payments/` is frozen by Accepted `docs/adr/0008-capstone-program-scope.md` and `programs/tsix_agent_payments/AGENTS.md` to two instructions (`register_agent`, `execute_payment`) and is owned by `@rehna-jp @alexcsl` in `.github/CODEOWNERS`.
- Therefore, this branch makes zero modifications to `programs/tsix_agent_payments/`, `Anchor.toml`, or `clients/`.
- On-chain spending enforcement is governed by `docs/adr/0015-agent-enforcement-swig-vs-vault.md` (Accepted 2026-12-10): TSIX adopted Swig via `agent-control` (`AC-03`) for Phase 2 MVP and explicitly deferred `programs/tsix_agent_vault` behind `RS-10` (shared exposure across direct payments and metered sessions) and `AC-09` (depth-3 ancestor-charging delegation). If `RS-10` or `AC-09` triggers a superseding ADR selecting a custom `programs/tsix_agent_vault` program, the program integrates cleanly by depending on `spending_engine = { path = "../../crates/spending_engine" }` and adopting the thin-wrapper layout below.

## Rule Delta Requiring ADR 0015 Approval Before Merging a New Program

- `.claude/rules/solana-programs.md` specifies `token_interface::transfer_checked` keeping both classic SPL and Token-2022 working for general platform programs.
- The Capstone 2 Shared Stablecoin Spending Authority specification explicitly pins **Legacy SPL Token only** (`TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA`) and rejects Token-2022 (`anchor_spl::token::{Token, Mint, TokenAccount, transfer_checked}`).
- Before creating `programs/tsix_agent_vault/`, record this Legacy-SPL-only exception explicitly inside ADR 0015 (or supersede it with a dedicated ADR if Token-2022 transfer-fee net-delta accounting is later formalized).

## Account Struct Layouts (Exact Parity With `crates/spending_engine/src/solana_adapter.rs`)

All four PDAs use `#[derive(InitSpace)]` and store their canonical bump. Replay-lock accounts (`PaymentReceipt`, `Session`) are never closed (lamports are never reclaimed to close the account), preserving permanent `(grant, payment_id)` and `(grant, session_id)` uniqueness on-chain.

```rust
// Policy PDA: seeds = [b"policy", owner.key().as_ref(), &policy_id.to_le_bytes()]
// Space: 8 + Policy::INIT_SPACE == 138 bytes (spending_engine::solana_adapter::POLICY_SPACE)
#[account]
#[derive(InitSpace)]
pub struct PolicyAccount {
    pub owner: Pubkey,
    pub policy_id: u64,
    pub mint: Pubkey,
    pub vault: Pubkey,
    pub lifetime_limit: u64,
    pub spent: u64,
    pub reserved: u64,
    pub version: u8,
    pub bump: u8,
}

// Grant PDA: seeds = [b"grant", policy.key().as_ref(), agent.key().as_ref()]
// Space: 8 + Grant::INIT_SPACE == 130 bytes (spending_engine::solana_adapter::GRANT_SPACE)
#[account]
#[derive(InitSpace)]
pub struct GrantAccount {
    pub policy: Pubkey,
    pub agent: Pubkey,
    pub recipient_token_account: Pubkey,
    pub lifetime_limit: u64,
    pub spent: u64,
    pub reserved: u64,
    pub active: bool,
    pub bump: u8,
}

// Session PDA: seeds = [b"session", grant.key().as_ref(), &session_id.to_le_bytes()]
// Space: 8 + Session::INIT_SPACE == 74 bytes (spending_engine::solana_adapter::SESSION_SPACE)
#[account]
#[derive(InitSpace)]
pub struct SessionAccount {
    pub grant: Pubkey,
    pub session_id: u64,
    pub maximum: u64,
    pub settled_amount: u64,
    pub expires_at: i64,
    pub status: u8, // 0 = Open, 1 = Settled, 2 = Closed
    pub bump: u8,
}

// PaymentReceipt PDA: seeds = [b"receipt", grant.key().as_ref(), &payment_id.to_le_bytes()]
// Space: 8 + PaymentReceipt::INIT_SPACE == 89 bytes (spending_engine::solana_adapter::PAYMENT_RECEIPT_SPACE)
#[account]
#[derive(InitSpace)]
pub struct PaymentReceiptAccount {
    pub grant: Pubkey,
    pub payment_id: u64,
    pub recipient_token_account: Pubkey,
    pub amount: u64,
    pub bump: u8,
}
```

## Critical Account Validation Constraints (Anchor 1.2.2)

1. **Legacy SPL Pinning (`REQ-04`, `REQ-05`, `REQ-47`)**:
   - Use `anchor_spl::token::{self, Mint, Token, TokenAccount, TransferChecked}` rather than `token_interface`.
   - Every token-touching instruction constrains:
     - `pub token_program: Program<'info, Token>` (rejects Token-2022 automatically)
     - `#[account(address = policy.mint)] pub mint: Account<'info, Mint>`
     - `#[account(mut, address = policy.vault, token::mint = mint, token::authority = policy, token::token_program = token_program)] pub vault: Account<'info, TokenAccount>`
2. **Hard Destination Pinning (`REQ-13`, `REQ-17`, `REQ-28`)**:
   - In `grant_agent`: `constraint = recipient_token.key() != policy.vault @ SpendingError::InvalidRecipient` and `token::mint = mint, token::token_program = token_program`.
   - In `direct_pay` and `settle_session`: `#[account(mut, address = grant.recipient_token_account, token::mint = mint, token::token_program = token_program)] pub merchant_token: Account<'info, TokenAccount>`.
3. **`GrantInactive` Checked Before Receipt or Session Allocation (`REQ-16`, `REQ-23`)**:
   - Following `programs/tsix_agent_payments` (`utils::create_pda` pattern), allocate `PaymentReceipt` and `Session` PDAs inside the handler **after** checking `constraint = grant.active @ SpendingError::GrantInactive` (and after passing the pure `spending_engine` validation checks), rather than using `#[account(init, ...)]` ahead of `grant.active`.
   - This guarantees a revoked agent replaying an old `payment_id` or `session_id` always fails with `GrantInactive` and never leaks or collides on PDA init errors.
4. **Revocation Safety on In-Flight Sessions (`REQ-33`, `REQ-38`)**:
   - `settle_session` and `close_session` account structs intentionally omit `constraint = grant.active`, while still enforcing `has_one = policy`, `has_one = agent` (on settle), `has_one = grant`, and `session.status == Open`.
5. **Anchor 1.2.2 CPI Pattern (`REQ-46`)**:
   - Pass `ctx.accounts.token_program.key()` (program ID, not `AccountInfo`) to `CpiContext::new_with_signer(...)` for `token::transfer_checked` signed by `policy` seeds `[b"policy", policy.owner.as_ref(), &policy.policy_id.to_le_bytes(), &[policy.bump]]`.
   - Because Solana rolls back all account writes on CPI failure, failed transfers leave zero receipt and zero counter mutation.
6. **Direct Delegation Into `crates/spending_engine/`**:
   - Handlers construct the pure `spending_engine` inputs from deserialized account data and `Clock::get()?.unix_timestamp`, run the verified accounting transition (`spending_engine::direct_pay`, `reserve_session`, `settle_session`, `close_session`, `withdraw_unreserved`), write back updated `Policy` / `Grant` / `Session` / `PaymentReceipt` fields, execute `token::transfer_checked` if required by the plan, and emit the matching event.

## Non-Destructive Integration Checklist for RS-10 / Superseding ADR

1. Keep `programs/tsix_agent_payments/` and `programs/tsix_payments/` untouched.
2. Under Accepted ADR 0015 (2026-12-10), use `INVARIANTS.md` and `properties.json` as the `RS-10` shared-exposure verification checklist for Swig `AuthorizationLock`.
3. If `RS-10` or `AC-09` triggers a superseding ADR selecting a custom `tsix_agent_vault` program:
   - Record the Legacy-SPL-only exception explicitly in that ADR.
   - Add `programs/tsix_agent_vault/` importing `spending_engine`.
   - Register `tsix_agent_vault` in `Anchor.toml`.
   - Add LiteSVM tests mirroring `crates/spending_engine/tests/requirements.rs`, `stateful_fuzz.rs`, and `adapter_tcb.rs` under `programs/tsix_agent_vault/tests/`.
   - Run `mise run build:program`, `mise run gen`, and `mise run test:program`.
