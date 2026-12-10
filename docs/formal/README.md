# Payment retry model

The [payment retry model](PaymentRetry.tla) specifies the server behavior for [ADR 0021](../adr/0021-idempotency-semantics.md) during one retention window. Each scope represents one account and one idempotency key for payment creation. Two scopes represent different accounts reusing the same key. The two bodies stand for distinct request fingerprints.

The first request reserves the key. A matching retry while reserved returns 409. A different body returns 422. If the reservation expires before execution, the same body can claim a new lease and the previous lease cannot commit. The commit stores the completed result and queues one durable job atomically. A matching retry after commit replays the result. An aborted reservation releases the key before any job is committed. A lost response can be represented by issuing another request immediately after commit.

TLC checks that each scope queues at most one job, only the current lease can commit, replies agree with the stored fingerprint and phase, and completed records stay fixed. The model caps each scope at two lease generations. The model assumes an atomic commit and does not cover retention expiry, crash recovery timing, job delivery, or blockchain submission.

Run with Java 11+ and [TLC v1.7.1](https://github.com/tlaplus/tlaplus/releases/tag/v1.7.1). The SHA-256 of the release jar is `d532ba31aafe17afba1130f92410d9257454ff7393d1eb2fe032f0c07f352da5`.

```text
cd docs/formal
java -cp <path-to-tla2tools.jar> tlc2.TLC -workers 1 -metadir <temporary-state-path> PaymentRetry
```

## One-time payment intent settlement

The [payment intent model](PaymentIntent.tla) describes the transition accepted in [ADR 0040](../adr/0040-direct-payment-intent-rail.md). A successful transaction applies the source debit, merchant and treasury credits, and paid transition atomically. Refused transactions leave the state unchanged. TLC checks two intent identifiers, two expiry values, and a three-unit payment with a one-unit fee. It checks at most one settlement per intent, conservation of the fee split, immutable terminal records, and refusal at or after expiry.

Use the same TLC command with `PaymentIntent` as the module name. The model abstracts away signer verification, account derivation and the token program. It does not replace tests of those implementation boundaries.

## Ledger batch invariants

The [ledger batch model](LedgerBatch.tla) considers two references and two mints. It checks that every committed batch balances separately for each mint and that committed entries remain fixed. The model includes a candidate whose total is zero across mints but whose individual mint totals are nonzero. An abandoned batch leaves committed history unchanged.

Run the same TLC command with `LedgerBatch` as the module name. PostgreSQL tests exercise the actual migration, transaction rollback and integer amounts across the full unsigned 64-bit token range. The seeded property test in `services/payments-core/db/migrations/ledger_property_test.go` mirrors `BalancedByMint` and `HistoryStaysFixed` against the migrated schema: random batches over two mints commit exactly when every mint nets to zero, committed rows never change, rejected batches leave no rows, and each mint nets to zero across all history. A failure prints its seed, and `PAYMENTS_LEDGER_PROPERTY_SEED` replays it.

## Policy mirror freshness

The [policy mirror model](PolicyMirror.tla) for [issue #74](https://github.com/dakewamama/TSIX/issues/74) uses one account, four finalized slots and an inclusive one-slot cache lag. This lag is a model bound. The current observation comes from a separate finalized-slot source, so a stalled delivery stream cannot advance its own watermark. Reordered or duplicate deliveries can prompt reads of finalized end-of-slot snapshots. Individual events provide neither whole-account state nor evidence of delivery completeness.

A cached snapshot can serve a precheck within the lag bound. A missing or stale snapshot triggers an RPC fallback. At completion, the RPC snapshot must meet the latest observed watermark and be at least as recent as the cache. Failure or an older result returns unavailable. A finalized account closure is a valid snapshot that the caller can use to deny a request. The on-chain program still enforces authorization at execution time.

Run the same TLC command with `PolicyMirror` as the module name. TLC checks snapshot accuracy, the freshness of returned reads, and monotonic mirror and watermark slots. Under weak fairness, a stopped chain's last snapshot and watermark eventually reach the mirror, and every fallback terminates. The model assumes finalized history is immutable and RPC snapshots are accurate. Runtime RPC behavior, database persistence, account scoping and convergence within a production slot budget require implementation tests.

`services/agent-control/src/policy_mirror` implements the model. `PolicyMirror::new` is `Init`, `observe` is `Observe`, `deliver` is `Deliver`, `request` is `Request` and `finish_rpc` is `FinishRPC`. `read_policy` runs `Request` and one `FinishRPC`, and completes a dropped read as cancelled so a fallback never stays pending. The code adds checks the model leaves to the implementation: only finalized snapshots of the requested account are accepted, and `Read::authorize` refuses every read other than a fresh mirror or verified RPC snapshot of an active policy.

## Settlement reconciliation

The [reconciliation model](Reconciliation.tla) covers the timeout and replay rules for [RS-11](https://github.com/dakewamama/TSIX/issues/43). A timeout exposes an unresolved outcome. A second provider is eligible only after authoritative evidence rules out settlement on the first. A repeated notification can carry the same settlement evidence in a different delivery envelope.

Run the same TLC command with `Reconciliation` as the module name. TLC checks one intent with two provider attempts and two possible delivery IDs per outcome. The evidence key represents a verified result for the attempt. The model assumes terminal evidence is truthful and irreversible. Once evidence exists, observation eventually runs. An ambiguous outcome can otherwise remain unresolved indefinitely. Recording evidence, updating the attempt, and posting settlement happen atomically.

Payments Core stores signed notifications by delivery ID. The RS-11 replay test in `services/payments-core/internal/intents/reconciliation_replay_test.go` drives duplicate, concurrent, conflicting, expired and out-of-order observations through the inbox, the version-checked intent transitions and the ledger in one PostgreSQL transaction, and maps each case to an action or invariant of this model. The [RS-11 record](../research/rs-11-reconciliation.md) lists the results and the open gaps: no exception queue for refused ambiguous evidence (PC-16), no authoritative failure transition, and no production component that applies verified evidence.

## Outbox order

The [outbox order model](OutboxOrder.tla) covers [ADR 0013](../adr/0013-river-outbox-no-broker.md) as implemented for [PC-07](https://github.com/dakewamama/TSIX/issues/51). "In order" means per aggregate: the events of one aggregate (for example one payment intent) reach the publisher in the order their transactions committed, with no gaps. Events of different aggregates have no relative order. A global order would serialize every producer on one lock and stall all delivery behind one failing consumer, while webhook consumers reason about one object at a time.

A producer takes the aggregate's stream row lock when it reserves the next sequence number and holds it until commit or rollback. The sequence, the outbox row, the state change and the River relay job commit together, so sequence order equals commit order and a rollback leaves no gap. A relay job locks the aggregate's cursor row, publishes the next sequence, and advances the cursor in the same transaction. A publisher failure rolls that transaction back and River retries the job, so the same event is offered again before any later one. A failure after delivery (a lost acknowledgement) can deliver the same event twice in a row. Consumers deduplicate on the event ID.

TLC checks two producers, two relays, two aggregates, two events per aggregate and two injected publisher failures. It checks that sequences follow commit order, visible rows form a prefix, the consumer sees each aggregate's commits in order once each apart from immediate redeliveries, and, under weak fairness for relays and producers, that every committed event is eventually published. Removing the stream lock makes TLC report a violation of `CommitOrderIsSequence`.

The model retries a failed publish without limit. River does not: it discards a relay job after its maximum attempts (25 by default), and a discarded aggregate stays behind until its next event queues a new job. The implementation therefore guarantees eventual publication only while attempts remain. A sweeper or an alert on discarded relay jobs is open work for PC-12, which also starts the River worker and raises the minimum runtime schema version.

Run the same TLC command with `OutboxOrder` as the module name. The model abstracts River's scheduling, retry delays and job retention. The PostgreSQL test in `services/payments-core/db/migrations/outbox_test.go` runs eight concurrent producers over four aggregates with rollbacks, injects failures before and after delivery, and checks the delivered stream against the state versions written in the same transactions.
