# Capstone traceability

Maps every requirement in the team specification to its instruction, its refusal error and the test that proves it. Tests live in `programs/tsix_agent_payments/tests/`. Run them with `mise run test:program`; run REQ-18 at depth with `mise run fuzz`.

| REQ | Type | Instruction | Error on refusal | Test |
|---|---|---|---|---|
| REQ-01 | Access | IX-01 `register_agent` | `MissingRequiredSignature` | `requirements.rs::req_01_registration_requires_owner_signature` |
| REQ-02 | Behavior | IX-01 | - | `req_02_registration_records_agent_for_owner` |
| REQ-03 | Refusal | IX-01 | `OwnerCannotBeAgent` | `req_03_refuses_owner_as_own_agent` |
| REQ-04 | Refusal | IX-01 | `AgentAlreadyRegistered` | `req_04_refuses_duplicate_registration` |
| REQ-05 | Access | IX-02 `execute_payment` | `MissingRequiredSignature` | `req_05_payment_requires_owner_signature` |
| REQ-06 | Access | IX-02 | `MissingRequiredSignature` | `req_06_payment_requires_agent_signature` |
| REQ-07 | Refusal | IX-02 | `AgentNotRegistered` | `req_07_refuses_agent_registered_only_for_another_owner` |
| REQ-08 | Refusal | IX-02 | `ZeroAmount` | `req_08_refuses_zero_amount` |
| REQ-09 | Refusal | IX-02 | `PaymentExpired` | `req_09_refuses_payment_at_expiry` |
| REQ-10 | Refusal | IX-02 | `PaymentAlreadyCompleted` | `req_10_refuses_reused_payment_id` |
| REQ-11 | Refusal | IX-02 | `UnsupportedMint` | `req_11_refuses_other_mint` |
| REQ-12 | Refusal | IX-02 | `WrongSourceOwner` | `req_12_refuses_source_owned_by_third_party` |
| REQ-13 | Refusal | IX-02 | `WrongDestinationOwner` | `req_13_refuses_destination_not_owned_by_merchant` |
| REQ-14 | Refusal | IX-02 | `SelfPayment` | `req_14_refuses_owner_as_merchant` |
| REQ-15 | Refusal | IX-02 | `InsufficientSourceBalance` | `req_15_refuses_insufficient_source_balance` |
| REQ-16 | Behavior | IX-02 | - | `req_16_transfers_exact_amount_to_merchant` |
| REQ-17 | Behavior | IX-02 | - | `req_17_receipt_records_signed_terms` |
| REQ-18 | Rule | IX-02 | - | `req_18_fuzz.rs::req_18_no_receipt_without_matching_transfer` |

Additional tests for the instruction cards:

| Card | Behavior | Test |
|---|---|---|
| IX-01 CPIs | Registration into a prefunded system-owned PDA (top up, allocate, assign) | `ix_01_registers_into_prefunded_pda` |
| IX-02 CPIs | Receipt into a prefunded system-owned PDA | `ix_02_creates_receipt_in_prefunded_pda` |
| IX-02 CPIs | A transfer the token program refuses rolls back the receipt | `ix_02_failed_transfer_leaves_no_receipt` |

## Validation order in IX-02

Each test changes one condition, so the order only matters when several conditions fail at once. The handler checks, in order: signatures, registration, amount, expiry, mint (mint and both token accounts), source owner, self-payment, destination owner, balance, unused payment ID. It then creates the receipt and calls `TransferChecked` in the same instruction.

## REQ-18 fuzz design

`req_18_fuzz.rs` drives a seeded sequence of random operations against one LiteSVM instance with two owners, three agents and two merchants:

- registrations, including self-registration and duplicates;
- payments with random amounts (including zero and above balance), payment IDs drawn from a small pool to force replays, expired terms, wrong sources and destinations, self-payments and missing signatures;
- freezing token accounts so the token program refuses the transfer.

After every payment it asserts that a failed transaction created no receipt and moved no tokens, and that a successful one created exactly one receipt whose recorded amount moved from the recorded source to the recorded destination with no other balance changing. The run fails unless at least one payment completed and at least one was refused, so neither check can pass without running.

## End to end on a validator

`mise run demo` (`tools/scripts/e2e-localnet.mjs`) runs the built program on a throwaway `solana-test-validator` and drives it only through `apps/capstone-cli`: one registration, one co-signed payment verified against its receipt and balances, then one refused attempt for REQ-03 and REQ-07 to REQ-15, each matched to its named program error, and a final check that no refusal moved tokens. CI runs it after the program build. Latest recorded run: [`demo-localnet.md`](demo-localnet.md).

REQ-01, REQ-05 and REQ-06 (missing signatures) are not reachable through the CLI, which always collects both signatures; the LiteSVM tests above prove them. REQ-04 (duplicate registration) is skipped by default and reachable with `--force` (covered by `mise run test:devnet` below).

## Devnet evidence

Recorded by `mise run deploy:devnet` (CP-10, run by a human with their wallet) in [`devnet.md`](devnet.md): program ID, test mint, token accounts and, with `--smoke`, one successful payment.

`mise run test:devnet` runs the deployed program through `apps/capstone-cli` and records [`devnet-tests.md`](devnet-tests.md): a fresh registration, a co-signed payment verified against the receipt and balances, and one refused attempt for REQ-03, REQ-04 and REQ-07 to REQ-15. REQ-02, REQ-16, REQ-17 and REQ-18 are checked there too. REQ-01, REQ-05 and REQ-06 stay LiteSVM-only because a signed devnet transaction cannot omit a required signature.
