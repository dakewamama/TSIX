# Payment retry model

The [payment retry model](PaymentRetry.tla) specifies the server behavior for [ADR 0021](../adr/0021-idempotency-semantics.md) during one retention window. Each scope represents one account and one idempotency key for payment creation. Two scopes represent different accounts reusing the same key. The two bodies stand for distinct request fingerprints.

The first request reserves the key. A matching retry while reserved returns 409. A different body returns 422. If the reservation expires before execution, the same body can claim a new lease and the previous lease cannot commit. The commit stores the completed result and queues one durable job atomically. A matching retry after commit replays the result. An aborted reservation releases the key before any job is committed. A lost response can be represented by issuing another request immediately after commit.

TLC checks that each scope queues at most one job, only the current lease can commit, replies agree with the stored fingerprint and phase, and completed records stay fixed. The model caps each scope at two lease generations. The model assumes an atomic commit and does not cover retention expiry, crash recovery timing, job delivery, or blockchain submission.

Run with Java 11+ and [TLC v1.7.1](https://github.com/tlaplus/tlaplus/releases/tag/v1.7.1). The SHA-256 of the release jar is `d532ba31aafe17afba1130f92410d9257454ff7393d1eb2fe032f0c07f352da5`.

```text
cd docs/formal
java -cp <path-to-tla2tools.jar> tlc2.TLC -workers 1 -metadir <temporary-state-path> PaymentRetry
```

## Ledger batch invariants

The [ledger batch model](LedgerBatch.tla) considers two references and two mints. It checks that every committed batch balances separately for each mint and that committed entries remain fixed. The model includes a candidate whose total is zero across mints but whose individual mint totals are nonzero. An abandoned batch leaves committed history unchanged.

Run the same TLC command with `LedgerBatch` as the module name. PostgreSQL tests exercise the actual migration, transaction rollback and integer amounts across the full unsigned 64-bit token range.

## Settlement reconciliation

The [reconciliation model](Reconciliation.tla) covers the timeout and replay rules for [RS-11](https://github.com/dakewamama/TSIX/issues/43). A timeout exposes an unresolved outcome. A second provider is eligible only after authoritative evidence rules out settlement on the first. A repeated notification can carry the same settlement evidence in a different delivery envelope.

Run the same TLC command with `Reconciliation` as the module name. TLC checks one intent with two provider attempts and two possible delivery IDs per outcome. The evidence key represents a verified result for the attempt. The model assumes terminal evidence is truthful and irreversible. Once evidence exists, observation eventually runs. An ambiguous outcome can otherwise remain unresolved indefinitely. Recording evidence, updating the attempt, and posting settlement happen atomically.

Payments Core currently stores signed notifications by delivery ID. Its PostgreSQL ledger can replay the same scoped reference and entries. The service still needs to apply verified settlement evidence to intent state and the ledger in one transaction, then expose the reconciliation result. The sandbox experiment in RS-11 remains open until it verifies that path.
