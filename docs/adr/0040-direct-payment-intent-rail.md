# 0040. Program settlement for one-time payment intents

- Status: Proposed
- Date: 2026-12-05
- Issue: [#64](https://github.com/dakewamama/TSIX/issues/64) (PP-01)
- Deciders: Dake, Alex, Jeremy
- Supersedes: none

## Context

PP-01 requires an intent to be payable only once. In [RS-08](../research/rs-08-direct-payment.md), two independently signed SPL transfers with the same Solana Pay reference finalized and each credited the merchant. The reference recovered both signatures. A server can deduplicate its own reconciliation records while the chain still moves funds twice. The [capstone program](../capstone/demo-localnet.md) shows the alternative. It atomically transfers funds and writes a receipt, then refuses another execution for the same payment ID.

## Decision

Implement the program-mediated direct rail described in the [system design](../architecture/system-design.md#4-on-chain-design-phase-2-candidates). Use a writable `PaymentIntent` PDA derived from the merchant account and intent UUID. An authorized merchant creates the intent with the mint, destination, gross amount, fee, treasury, expiry and reference fixed in the intent. The payer authorizes the source debit by signing the transaction.

`pay_intent` checks the registered merchant, allowed mint, signed payer, source and destinations, intent status and expiry. It debits the gross amount and transfers the net amount and fee in the same instruction. The transaction marks the intent paid only if every transfer succeeds. A paid intent remains allocated and terminal so its identifier cannot be reinitialized or charged again. A cancelled intent cannot be paid.

For the first implementation, support the classic SPL Token program and allowlisted test mints. Token-2022 hooks and transfer fees need their own tests before admission. The reference remains an optional discovery key. A program event identifies the paid intent, its mint, the exact merchant and treasury amounts, and the reference. Downstream reconciliation verifies the finalized transaction and intent account.

## Alternatives considered

| Option | Trade-off |
|---|---|
| Direct Solana Pay SPL transfer | Works with transfer request wallets. One reference can settle multiple independent transfers. |
| Extend the capstone instruction directly | Reuses its receipt pattern. Its owner and registered-agent co-signing requirement would couple merchant payment creation to agent registration. |

## Consequences

- Clients using this rail must support the TSIX program transaction. Plain SPL transfers can remain a separate compatibility path with duplicate detection and reconciliation.
- #53 persists the instruction terms and signed transaction before submission. It uses finality and the program account to advance the payment state.
- The [settlement model](../formal/PaymentIntent.tla) checks one successful settlement per intent, immutable terminal records, and conservation of the fee split. Program tests still need to establish the corresponding account constraints, signer checks, atomic transfers and replay refusal.
