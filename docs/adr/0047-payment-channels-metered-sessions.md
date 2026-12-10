# 0047. Payment Channels v1 for metered sessions and shared exposure experiments

- Status: Proposed
- Date: 2026-12-09
- Issue: [#35](https://github.com/dakewamama/TSIX/issues/35) (RS-03)
- Deciders: Dake, Alex, Jeremy
- Supersedes: none

## Context

`docs/architecture/system-design.md` section 0.3 places post-MVP metered sessions (Flow D, `X-02`) and Experiment 3 (`RS-10`, shared exposure between a direct payment and a metered session) behind the `RS-03` selection gate evaluating Payment Channels v1 (`solana-foundation/payment-channels`).

[RS-03](../research/rs-03-payment-channels.md) inspected `solana-foundation/payment-channels@ab36e9b4d07b7ccdc49f93986fa774fe9e4c5eba` (`MIT` license, July 2026 Cantina audit) and exercised the deployed devnet program `CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX` in Surfpool forked from devnet (`surfpool 1.5.0`). It verified escrowed deposits (`open` and `topUp`), Ed25519 precompile cumulative vouchers (`settle` and `settleAndSeal`), replay/over-deposit/signer/expiry/channel-binding refusals, forced `requestClose` plus post-grace `seal`, mid-grace `settleAndSeal` overrides, and immediate un-gated unused-capacity refunds (`withdrawPayer`).

It also answered the exposure-accounting questions from the spec: while a channel is `OPEN` or `CLOSING`, `Channel.deposit` is the committed ceiling (`unresolved = deposit - settled`), `Channel.settled` is the irreversible settled claim, and `Channel.payout_watermark` tracks payouts already distributed; `withdrawPayer` (or `distribute`) on `SEALED` releases unused `deposit - settled` immediately without waiting on the `1,500`-slot `OPEN_SLOT_WINDOW` reclaim gate. The harness exercised `withdrawPayer` only; `distribute`, the `OPEN_SLOT_WINDOW` reclaim gate, and the `payout_watermark <= settled <= deposit` invariant are from program source (`program/payment_channels/src/instructions/distribute.rs`, `instructions/reclaim.rs`, `constants.rs`, `state/channel.rs`), not exercised by the harness.

## Decision

Adopt `solana-foundation/payment-channels` (`CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX`, MIT license, pinned source `ab36e9b4d07b7ccdc49f93986fa774fe9e4c5eba`) for `RS-10` shared-exposure testing and post-MVP metered sessions (`X-02`), rather than building a custom channel program:

- Keep metered sessions post-MVP (`X-02`, #99) per `system-design.md` section 0.3; do not introduce a custom payment-channel program in `programs/`.
- Use `payment_channels_client` (`0.1.0`, Solana v3 crates) for Rust services or generate an internal workspace TypeScript client targeting `@solana/kit@8.6.0` (`ADR 0026`) from `payment_channels.json` rather than depending on the unpublished `@payment-channels/client` (`@solana/kit ^6.1.0`).
- Map channel state to TSIX's `Financial commitment` record (`system-design.md` section 0.4) using `Channel` account watermarks (`deposit`, `settled`, `payout_watermark`), never raw escrow ATA token balances.
- Verify Swig-to-channel budget coupling (`deposit` deduction vs `withdrawPayer` refund without `TokenLimit` replenishment) and `AuthorizationLock` coordination in `RS-10` (#42).

## Alternatives considered

| Option | Why not |
|---|---|
| Build a custom metered-session escrow and voucher program | Duplicates an MIT-licensed, Cantina-audited Pinocchio program live on devnet and adds full program development and security audit overhead before any product gap is proven. |
| Depend directly on `@payment-channels/client` (`0.1.0`) | Not published on npm and pins `@solana/kit ^6.1.0`, conflicting with TSIX's `@solana/kit@8.6.0` workspace pin. |

## Consequences

- Positive: Gives `RS-10` and `X-02` a live, audited, MIT-licensed escrow-and-voucher settlement primitive compatible with SPL Token, Token-2022, self-CPI indexing, and TSIX's Solana v3 Rust workspace.
- Negative: Cluster deployments of `distribute` on `SEALED` require knowing the cluster's compiled `TREASURY_OWNER` ATA (while `withdrawPayer` works directly without a treasury account), and unused capacity refunds (`withdrawPayer` / `distribute`) return tokens to an ATA without decrementing a Swig `TokenLimit` spend counter (from program source, `instructions/withdraw_payer.rs`, not exercised by the harness; `RS-10` must confirm).
- Follow-up issues: `RS-10` (#42), `X-02` (#99), `RS-12` (#44).

## References

- Selection gate record: [docs/research/rs-03-payment-channels.md](../research/rs-03-payment-channels.md)
- [docs/architecture/system-design.md](../architecture/system-design.md) sections 0.3 and 0.4
- [ADR 0015](0015-agent-enforcement-swig-vs-vault.md) (Agent spending enforcement: Swig vs vault)
- [ADR 0025](0025-build-vs-buy-gate.md) (Build-versus-buy selection gate)
- [ADR 0026](0026-codama-clients-and-kit.md) (Codama-generated program clients on `@solana/kit`)
