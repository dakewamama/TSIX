# RS-11 reconciliation of duplicate and ambiguous results

- Issue [#43](https://github.com/dakewamama/TSIX/issues/43)
- Model [Reconciliation.tla](../formal/Reconciliation.tla), described in [docs/formal](../formal/README.md#settlement-reconciliation)
- Store: migration `000009_payment_intents` (version-checked confirm, finalize and expire transitions, unique `settlement_signature`), migration `000005_payment_ledger` (append-only batches that balance per mint, one batch per scoped reference)
- Test: [`services/payments-core/internal/intents/reconciliation_replay_test.go`](../../services/payments-core/internal/intents/reconciliation_replay_test.go)
- Network: none. The replay builds chain-indexer deliveries locally and signs them with a fixture inbox secret. No devnet or mainnet transaction is read or sent.

## Reproduce

The test needs a disposable PostgreSQL database named `payments_migration_test`. It creates and drops its own `payments_reconciliation_replay_test` database beside it and applies every migration.

```powershell
cd services/payments-core
$env:CGO_ENABLED = '0'
$env:PAYMENTS_MIGRATION_TEST_DATABASE_URL = 'postgres://postgres@localhost:55435/payments_migration_test?sslmode=disable'
go test -count=1 -v -run TestReconciliationReplay ./internal/intents/
```

Without the variable the test skips.

## Replay path

Each observation carries a signature, a commitment (`processed`, `confirmed` or `finalized`) and the chain execution time. Deliveries go through the signed `webhooks.Inbox`, which deduplicates on the delivery ID `<sha256(signature)>-<commitment>`. The test helper `apply` then performs the model's `Observe` in one PostgreSQL transaction:

1. Read the intent.
2. For `confirmed` evidence, or `finalized` evidence on an unpaid intent, call `intents.RecordConfirmation` with the read version.
3. For `finalized` evidence, call `RecordPaymentFinality` with the same signature, then `ledger.Post` one balanced batch under the reference `payment_intent:<id>:settlement`.

A refused transition returns `pgx.ErrNoRows` and rolls the whole transaction back, so the intent and the ledger stay unchanged. A signature that already confirmed another intent returns `intents.ErrSignatureReused`. Only finalized evidence posts to the ledger, as in the model.

The helper lives in the test because Payments Core has no production component that applies verified chain evidence yet. The transitions and the ledger it calls are the production code.

## Results

Run on 2026-12-10, Go 1.25.4, PostgreSQL 18, Windows. All seven subtests passed, and five repeated runs passed.

| Case | Subtest | Model action / invariant | End state asserted |
|---|---|---|---|
| Same signature observed twice | `same_signature_twice/Observe_AtMostOneSettlementPost` | `Observe` with an existing evidence key; `AtMostOneSettlementPost` | Identical redelivery returns 204, same delivery ID with a different body returns 409. Second apply refused with `pgx.ErrNoRows`. Intent `succeeded` v3, one ledger batch, 1,000,000 base units credited. The same signature on a second intent is refused with `ErrSignatureReused`; that intent stays `requires_payment` v1 with no batch. |
| Concurrent duplicate | `concurrent_duplicate/Observe_AtMostOneSettlementPost` | Atomic `Observe`; `AtMostOneSettlementPost` | Four concurrent finalized applies: exactly one commits, three are refused. `succeeded` v3, one batch. |
| Two signatures for one intent | `two_signatures_one_intent/FailoverNeedsVerifiedFailure` | `Submit(2)` guard; `FailoverNeedsVerifiedFailure` | Second signature refused at confirmed and finalized while the first is unresolved (`processing` v2, signature D, no batch). After the first finalizes, the second is still refused. `succeeded` v3 bound to the first signature, one batch. |
| Confirmation then conflicting finality | `confirmation_then_conflicting_finality/AmbiguityPersistsUntilObserved` | `AmbiguityPersistsUntilObserved`, `TimeoutIsVisible` | Finality for a different signature is refused. The intent stays visibly `processing` v2 with the confirmed signature and no batch. Matching finality then gives `succeeded` v3 and one batch. |
| Observation after expiry | `observation_after_expiry/TerminalNeedsEvidence` | `TerminalNeedsEvidence`; refusal at or after expiry from [PaymentIntent.tla](../formal/PaymentIntent.tla) | Confirmation executed after `expires_at` is refused (`requires_payment` v1). After expiry is recorded, finalized evidence executed before `expires_at` is refused. `expired` v2, no batch. |
| Out-of-order commitments | `out_of_order_commitments/KnownOutcomeEventuallyObserved` | `Observe` in any order; `KnownOutcomeEventuallyObserved` | Finalized first: `succeeded` v3, one batch; the later confirmed is refused; a `processed` delivery is rejected by the inbox with 401 and not stored. Confirmed first: `processing` v2, no batch, then `succeeded` v3, one batch; the late confirmed redelivery is refused. |
| Ledger total | `ledger_balances/SettlementMatchesFinalization` | `SettlementMatchesFinalization` | Six succeeded intents and six ledger batches in the database. Every mint nets to zero. |

The acceptance criterion holds for these cases: settlement evidence is never counted twice, and an unresolved intent stays visible as `processing` with its bound signature until matching finalized evidence arrives.

## Gaps

- **No exception mechanism.** Every ambiguous case is refused with `pgx.ErrNoRows` and leaves no record of the refused evidence. A second signature that paid the same intent, finalized evidence for an expired intent, and a conflicting finality all need a durable exception entry so an operator can refund or resolve them. [PC-16 #60](https://github.com/dakewamama/TSIX/issues/60) owns that queue; this experiment does not add one.
- **No authoritative failure transition.** The store has no `processing` to `failed` transition, so the model's `Resolve(a, "authoritatively_failed")` cannot be recorded. An intent whose confirmed transaction is dropped stays `processing`, which keeps it unresolved as the rules require but cannot release it.
- **No production applier.** The `apply` composition is test code. The service still needs a job that reads the inbox, verifies evidence against finalized chain state and runs this transaction.
- **Expiry relies on the caller.** `ExpireStoredPaymentIntent` trusts `verified_unpaid_through`. The test shows that a later contradiction is refused, not that the caller verified the chain.
- The `processed` commitment is refused by the inbox delivery ID check (401), before the body check that would return 422.
- Hosted CI is billing-locked. The evidence above is from a local run.
