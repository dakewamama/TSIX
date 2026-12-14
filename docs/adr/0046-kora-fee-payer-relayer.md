# 0046. Fee payment and relayer: Kora sidecar versus custom payments-core relayer

- Status: Proposed (decided by RS-05)
- Date: 2026-12-09
- Issue: [#37](https://github.com/dakewamama/TSIX/issues/37) (RS-05)
- Deciders: Dake, Alex, Jeremy
- Supersedes: none

## Context

`docs/architecture/system-design.md` section 0.3 places gasless and fee-abstracted Solana transaction relaying behind the `RS-05` selection gate, comparing Kora (`solana-foundation/kora`) against building a custom relayer inside `services/payments-core` (Go). Without a relayer, payers and agents must hold native SOL for transaction fees, and any service fee-payer key must still be protected against arbitrary SOL, SPL Token, or Token-2022 drainage across both top-level instructions and inner CPIs.

[RS-05](../research/rs-05-kora.md) inspected `solana-foundation/kora` `v3.0.0` (`22648976aa14f8b1284f5fd427d9e17857ae234f`, MIT license) and `@solana/kora@0.3.0` (MIT license, targeting `@solana/kit@^8.5.0`, compatible with TSIX's `@solana/kit@8.6.0`). Against a local Surfpool fork of devnet, it verified gasless SPL Token and Token-2022 `TransferChecked` execution for a zero-SOL user (`signAndSendTransaction` and `signTransaction` plus caller broadcast), Kora fee sponsorship for TSIX's multi-signer `tsix_agent_payments` capstone instructions (`register_agent` and `execute_payment`), margin-mode SPL fee reimbursement (`estimateTransactionFee` plus `getPaymentInstruction`), and policy refusals for disallowed programs, fee-payer SOL/SPL/ATA drainage, priority-fee caps, missing user signatures, and missing API keys.

The inspection also surfaced four integration constraints:
1. `kora-lib` `3.0.0` pins `solana-sdk = "4.1.0"` and `rust:1.97` (`nightly-2026-07-13` in `rust-toolchain.toml`), whereas TSIX pins Rust `1.89.0` with Solana v3 crates (`agent-control`, `chain-indexer`) and runs `payments-core` in Go.
2. `ADR 0021` requires persisting a transaction signature before broadcast. Kora's `signTransaction` returns the signed wire transaction without broadcasting, whereas `signAndSendTransaction` broadcasts internally (and `respond_after = "signed"` broadcasts in a background task with zero delivery guarantee). Enabling `[kora.lighthouse]` appends an assertion inside `signTransaction` and invalidates pre-existing client signatures.
3. In `services/agent-control/src/inspection/mod.rs` (`AC-05`), pre-signature inspection currently requires `account_keys[0] == intent.payer` (`FeePayerMismatch`) and rejects multiple token transfers (`MultipleTransfers`) and unchecked `Transfer` (`UncheckedTransfer`), while `@solana/kora@0.3.0` `getPaymentInstruction` emits an unchecked classic SPL `Transfer`.
4. Kora's Runtime Verification audit (`audits/20251119_runtime-verification.pdf`) covers through commit `8c592591`; `v3.0.0` (`22648976`) includes post-audit commits marked unaudited in `audits/AUDIT_STATUS.md`.

## Decision

Adopt Kora (`solana-foundation/kora` `v3.0.0`, MIT license, `@solana/kora@0.3.0`) as an external JSON-RPC 2.0 sidecar relayer behind a narrow `Relayer` interface in `payments-core` (`PC-08`) and `agent-control` (`AC-07`), and drop building a custom transaction-validation relayer inside `payments-core`:

- Run `kora` as a standalone container/sidecar rather than linking `kora-lib` into TSIX's Rust workspace, preserving TSIX's Rust `1.89.0` / Solana v3 crate pins and Go `payments-core` boundary.
- Default to sponsored gasless mode (`price.type = "free"`) with hardened `fee_payer_policy` (all `system.*`, `spl_token.*`, `token_2022.*`, and `alt.*` fee-payer outflow permissions set to `false`), explicit `allowed_programs`, `max_allowed_lamports`, `max_priority_fee_lamports`, and API key / HMAC authentication (`[kora.auth]`).
- Use `signTransaction` (sign-only, with `[kora.lighthouse] enabled = false` when client signatures are already attached) for payment flows that must persist the transaction signature in PostgreSQL before broadcasting (`ADR 0021`), keeping `sig_verify = false` during pre-sign simulation so Kora's unsigned fee-payer slot does not fail RPC simulation while Kora validates non-fee-payer signatures.
- Configure Kora's built-in `turnkey` signer backend (`solana-keychain`) in deployed environments to match `ADR 0010`, and `memory` signers in local development.
- Update `agent-control` transaction inspection (`AC-05`) to accept an allowlisted Kora fee-payer public key distinct from `intent.payer` before routing agent executions through Kora. If token-reimbursed fee collection (`price.type = "margin"` or `"fixed"`) is enabled later, construct `TransferChecked` fee transfers explicitly (including Token-2022 mints) instead of `@solana/kora`'s unchecked `getPaymentInstruction` helper, and permit that bounded second transfer in `AC-05`.
- Reconcile Kora's post-`8c592591` audit baseline (or pin an audited tag) as part of mainnet readiness (`X-07`).

## Alternatives considered

| Option | Why not |
|---|---|
| Build a custom fee-payer relayer in `payments-core` (Go) | Duplicates Kora's simulation-backed CPI inspection, `fee_payer_policy` drainage guards, Token-2022 extension/transfer-hook checks, priority-fee caps, and multi-signer Turnkey pool. |
| Embed `kora-lib` (`3.0.0`) inside `services/agent-control` (Rust) | Pulls `solana-sdk 4.1.0` and newer Rust toolchain requirements into a Rust `1.89.0` / Solana v3 workspace and couples `payments-core` (Go) to `agent-control` (Rust). |
| Enable `[kora.lighthouse]` or `respond_after = "signed"` in `signAndSendTransaction` | `[kora.lighthouse]` mutates the message in `signTransaction` and invalidates prior client signatures; `respond_after = "signed"` returns before broadcast and violates `ADR 0021` delivery/persistence rules. |

## Consequences

- Positive: Gives both `payments-core` and `agent-control` gasless fee sponsorship and optional SPL fee reimbursement over JSON-RPC 2.0 with Turnkey MPC support (`ADR 0010`), CPI-level fee-payer protection, and zero workspace dependency conflicts (`@solana/kora@0.3.0` aligns with `@solana/kit@8.6.0`).
- Negative: Adds one stateless sidecar process (`kora`) to Docker Compose and Fly.io deployments; `AC-05` inspection must be updated to allow an external fee payer; production mainnet launch (`X-07`) must address the post-`8c592591` audit gap in Kora `v3.0.0`.
- Follow-up issues: `PC-08` (#52), `PC-09` (#53), `AC-05` (#75), `AC-07` (#77), `RS-12` (#44), `X-07` (#104).

## References

- Selection gate record: [docs/research/rs-05-kora.md](../research/rs-05-kora.md)
- [docs/architecture/system-design.md](../architecture/system-design.md) sections 0.3, 5, and 6
- [ADR 0010](0010-non-custodial-turnkey.md) (Non-custodial signing with Turnkey MPC)
- [ADR 0021](0021-idempotency-semantics.md) (Idempotency semantics and signature persistence before broadcast)
- [ADR 0025](0025-build-vs-buy-gate.md) (Build-versus-buy selection gate)
