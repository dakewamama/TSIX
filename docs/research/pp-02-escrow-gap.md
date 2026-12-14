# PP-02 escrow gap analysis

- Issue [#65](https://github.com/dakewamama/TSIX/issues/65) (PP-02)
- Decision input for [RS-12 #44](https://github.com/dakewamama/TSIX/issues/44)
- Recorded 2026-12-12

## Question

PP-02 is titled "Escrow (if needed after M2)" and asks for four behaviors: fund, release, refund, dispute. This note records which of those already ship on chain, which are missing, and what would actually have to be built. It is an analysis only. It changes no code and does not mark any component decided; that is RS-12's job.

## What ships today

| Component | Program | Today | What it cannot do |
|---|---|---|---|
| Settlement intents | [`tsix_payments`](../../programs/tsix_payments/src/lib.rs) `9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1` ([ADR 0040](../adr/0040-direct-payment-intent-rail.md), Accepted) | `initialize_config`, `register_merchant`, `create_intent`, `pay_intent`, `cancel_intent`. `PaymentIntent` is a one-shot record and `pay_intent` moves payer to merchant and treasury in the same transaction. | It holds nothing. There is no escrow account, release time or arbiter in the program. The `Escrow`, `Plan` and `SubVault` rows in `system-design.md` are design candidates, not deployed code. |
| Payment Channels v1 | `CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX` ([ADR 0047](../adr/0047-payment-channels-metered-sessions.md), Proposed) | `open` and `topUp` escrow token balance into `ATA(channel)`. `settle` commits an Ed25519-signed cumulative voucher and needs no signer account. `settleAndSeal` is payee-signed. `requestClose` is payer-started, and `seal` is permissionless after `grace_period`. `withdrawPayer` is payer-signed and returns `deposit - settled` once. `distribute` pays recipients with basis-point splits. | No third-party authority. `settled` is controlled by the payee's voucher signer. Each escrow is a 256-byte channel PDA with rent and a 1,500-slot reclaim gate. |
| Swig authorization lock | `swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB` ([RS-10 evidence](https://github.com/dakewamama/TSIX/pull/209), #42) | Reserves a balance on one asset account and blocks other roles from taking it below the reserve. | Release is creator-only and explicit. There is no beneficiary, no timeout transfer and no arbiter. Inflows do not raise or release the lock. |

Evidence for the Payment Channels behavior is the signed run in [rs-03-payment-channels.md](rs-03-payment-channels.md). Evidence for the Swig lock behavior is the signed run in [PR #209](https://github.com/dakewamama/TSIX/pull/209), which lands `docs/research/rs-10-shared-exposure.md`.

## Mapping the four PP-02 behaviors

| PP-02 behavior | Closest shipped mechanism | Covered |
|---|---|---|
| Fund | Payment Channels `open` / `topUp`, or a plain transfer into a token account. Settlement intents never hold funds. | Partly. Covered for a fixed deposit known up front; not covered for variable final amounts. |
| Release after timeout needs no permission | `requestClose` is payer-started, `seal` after `grace_period` is permissionless. The token movement that follows is `withdrawPayer` (payer-signed) or `distribute`. | Partly, and the direction is the opposite default. The timeout releases the uncommitted remainder to the payer, while the payee can settle up to `deposit` at any time. |
| Refund | Payment Channels `withdrawPayer` returns `deposit - settled` to the payer. | Partly. A refund of an amount already settled is a voluntary payee transfer, not an escrow reversal. |
| Arbiter path | None. | No. |

## The actual gap

Three things are missing, in descending order of importance.

1. **Third-party authority over escrowed funds.** Nothing shipped lets a key other than the payer or the payee's voucher signer move an escrowed balance. Payment Channels makes the payee's `authorized_signer` the only source of `settled`, and a post-settlement refund is a voluntary transfer. Swig `AuthorizationLock` release belongs to the lock creator. An arbiter therefore needs either a new instruction and account with arbiter-gated release, or a 2-of-3 authority (payer, payee, arbiter), which Payment Channels does not model because settlement is a single voucher signer.

2. **The timeout default is undecided.** PP-02 says only "release after timeout needs no permission". Payment Channels already does that, but it returns unused funds to the payer. A merchant-protective escrow releases the full amount to the merchant when the buyer goes silent. These are opposite defaults and the issue does not say which one the product wants. This is a product and custody question, not an Anchor pattern.

3. **Operational fit.** Payment Channels is built for long-lived metered sessions. Using one channel per order pays a 256-byte PDA, its rent, a separate escrow ATA and the 1,500-slot reclaim gate per order, and requires the deposit up front. That is acceptable for fixed-price orders and poor for high-volume variable checkout.

## Options for RS-12

| Option | What it means | Consequence |
|---|---|---|
| A. Close PP-02 as redundant | One-shot payments use settlement intents, metered sessions use Payment Channels, and the platform offers no custody or dispute layer. | Smallest surface. PP-02's arbiter acceptance criterion is dropped. |
| B. Rescope PP-02 to the arbiter slice | Keep everything else on Payment Channels or intents and add only a dispute path: an arbiter-gated release or refund on `tsix_payments`. | The issue keeps its "arbiter path tested" criterion. The permissionless part of the timeout is only the `seal` transition; the token release after it still needs `withdrawPayer` or `distribute`, so the criterion needs rewording either way. |
| C. Build the designed `Escrow` PDA | Implement `["escrow", merchant, escrow_id]` with payer, amount, release time and arbiter as `system-design.md` describes. | Duplicates custody that Payment Channels already provides for the non-dispute path. Needs an ADR and a program surface. |
| D. Off-chain arbitration with a 2-of-3 authority | Payer, payee and arbiter sign through a multisig or a Swig role set, with the platform holding no custody. | Cheapest trust model if arbitration is a support workflow. No current M2 spike covers the multisig or Swig arrangement, so it needs its own evaluation before it is adopted. |

Recommendation for RS-12: choose A if disputes are out of scope for the platform phase, D if disputes are a support workflow that does not need trustless resolution, and B only if the product needs on-chain, trustless arbitration. C is the weakest option because it pays for an escrow account on every order to cover a dispute path that may never be used.

## What is needed before implementation

1. A product answer on the timeout default: payer or merchant.
2. A custody answer: does TSIX hold the arbiter key, or does a third party.
3. If B: an ADR for the dispute instruction, then the two PP-02 acceptance tests against it.
4. If D: a selection spike on the multisig or Swig authority arrangement, since ADR 0047 and RS-01 do not cover third-party co-approval of a transfer.

## Limits of this analysis

- It is a source and evidence review. No new live run was made for this note.
- Payment Channels `distribute`, the basis-point splits and the 1,500-slot reclaim gate come from program source and the RS-03 record, not from a run in this note.
- `tsix_payments` currently has no escrow, plan or subscription code. The escrow row in `system-design.md` is a candidate until RS-12 decides it.

## References

- [RS-03 Payment Channels v1](rs-03-payment-channels.md)
- [RS-10 shared exposure evidence](https://github.com/dakewamama/TSIX/pull/209)
- [ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md) Agent spending enforcement: Swig versus custom tsix_agent_vault
- [ADR 0025](../adr/0025-build-vs-buy-gate.md) Build-versus-buy selection gate
- [ADR 0040](../adr/0040-direct-payment-intent-rail.md) Program settlement for one-time payment intents
- [ADR 0047](../adr/0047-payment-channels-metered-sessions.md) Payment Channels v1 for metered sessions and shared exposure experiments
