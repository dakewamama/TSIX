# programs/tsix_agent_payments

Capstone Anchor program. Spec: `docs/architecture/system-design.md` section 0.1 (REQ-01 to REQ-18, IX-01, IX-02). The spec wins over any other design.

## Scope

- Exactly two instructions: `register_agent(agent)` and `execute_payment(payment_id, merchant, amount, expires_at)`.
- Accounts: `AgentRegistration` `["agent", owner, agent]` and `PaymentReceipt` `["receipt", owner, payment_id]`. Document the seeds in a doc comment on each account struct.
- No update or close instruction for either account. Do not add budgets, sessions, delegation or revocation here; those are platform work.
- The test mint comes from build configuration, never a literal inside handler code.

## Anchor 1.2 specifics

- Toolchain: Anchor 1.2.2, Agave 3.1.14 (pinned in `mise.toml`). TS package is `@anchor-lang/core`.
- `CpiContext::new` takes the program ID, not the program `AccountInfo`.
- Duplicate mutable accounts fail unless the constraint allows it (`dup`). Do not add `dup` to silence an error; fix the account list.
- Use `token_interface` types and `transfer_checked` with the mint decimals. Never use plain `transfer`.
- PDAs are created by `utils::create_pda` rather than `#[account(init, ...)]`, so an existing account returns the spec's named error (`AgentAlreadyRegistered`, `PaymentAlreadyCompleted`) and a prefunded system-owned PDA is topped up, allocated and assigned as the instruction cards require. Size accounts with `InitSpace` and store the `bump`.
- Missing owner or agent signatures return `MissingRequiredSignature` (spec REQ-01, REQ-05, REQ-06) via `signer @ ProgramError::MissingRequiredSignature`.

## Safety

- `overflow-checks = true` in the release profile. Use checked math (`checked_add`, `checked_sub`) and return a named error on overflow.
- Every refusal returns the named error from the spec (`OwnerCannotBeAgent`, `AgentNotRegistered`, `PaymentExpired`, ...). Never use a generic error where a named one exists.
- Create the receipt and do the transfer in the same instruction so a failed transfer rolls back the receipt (REQ-18).
- Validate account ownership, mint and token program explicitly; do not rely on the client.
- Emit an event for each successful instruction.

## Tests

- LiteSVM in Rust. One shared fixture: owner O, agent A, merchant M, mint T, source 100, destination 0, payment 30.
- One test per requirement, named `req_XX_<what>` (for example `req_10_refuses_reused_payment_id`). A test asserts the named error and the balances.
- REQ-18 is covered by `tests/req_18_fuzz.rs`, a seeded sequence fuzz that runs in `cargo test` (8 seeds) and at depth in `mise run fuzz` (64 seeds, 400 steps). Coverage-guided `anchor fuzz` (Crucible) can be added on Linux CI later.
- After changing the IDL, run `mise run gen` so `clients/` stays in sync.
