# 0040. Program settlement for one-time payment intents

- Status: Accepted
- Date: 2026-12-05
- Accepted: 2026-12-10
- Issue: [#64](https://github.com/dakewamama/TSIX/issues/64) (PP-01)
- Deciders: Dake, Alex, Jeremy
- Supersedes: none

## Context

PP-01 requires an intent to be payable only once. In [RS-08](../research/rs-08-direct-payment.md), two independently signed SPL transfers with the same Solana Pay reference finalized and each credited the merchant. The reference recovered both signatures. A server can deduplicate its own reconciliation records while the chain still moves funds twice. The [capstone program](../capstone/demo-localnet.md) shows the alternative. It atomically transfers funds and writes a receipt, then refuses another execution for the same payment ID.

## Decision

Implement the program-mediated direct rail described in the [system design](../architecture/system-design.md#4-on-chain-design-phase-2-candidates). Use a writable `PaymentIntent` PDA derived from the merchant account and intent UUID. A registered merchant signs creation. The program validates the mint and derives the settlement destination, treasury and fee from the canonical `Merchant` and `PayConfig` accounts. It fixes those terms, the gross amount, expiry and reference in the intent. The payer authorizes the source debit by signing the transaction.

`pay_intent` checks the registered merchant, allowed mint, signed payer, source and destinations, intent status and expiry. It uses checked integer arithmetic in mint base units, requires positive gross and positive net, and permits a zero fee. It rejects aliases between the source, merchant destination and any treasury account credited by the transaction. The gross debit, net credit, fee credit and paid status commit together. Only the registered merchant authority may cancel an open intent. Paid and cancelled intent PDAs remain allocated permanently. An expired intent remains ineligible for payment and its address cannot be reused.

For the first implementation, support the classic SPL Token program and allowlisted test mints. Token-2022 hooks and transfer fees need their own tests before admission. Preserve the public request reference for discovery. Payments Core returns the rail and canonical program intent address in the payment response. A program event identifies the paid intent, its mint, the exact merchant and treasury amounts, and the reference.

Each logical intent uses one rail throughout its lifetime. Program-rail retries reuse the same PDA and the same signed transaction while valid. A plain transfer carrying a program intent's reference goes to reconciliation as an unmatched movement for review. It cannot settle the program intent, and automated retries pause while that movement is unresolved. A separate SPL compatibility intent may reconcile duplicate transfers under its own policy.

Payments Core verifies the program ID, canonical intent PDA and expected terms before recording a confirmed payment as pending. It verifies finality and the terminal intent state before making the balance available. A reference lookup can locate candidate transactions. A successful invocation of the expected program for the canonical PDA establishes the settlement match.

## Alternatives considered

| Option | Trade-off |
|---|---|
| Direct Solana Pay SPL transfer | Works with transfer request wallets. One reference can settle multiple independent transfers. |
| Extend the capstone instruction directly | Reuses its receipt pattern. Its owner and registered-agent co-signing requirement would couple merchant payment creation to agent registration. |

## Consequences

- Clients using this rail must support the TSIX program transaction.
- #53 persists the instruction terms and signed transaction before submission. It uses finality and the program account to advance the payment state.
- The [settlement model](../formal/PaymentIntent.tla) checks one successful settlement per intent, immutable terminal records, and conservation of the configured split. Program tests must verify account and signer constraints, actual token balance changes, rollback when the second transfer fails, and refusal of independently signed competing transactions against the same PDA.
