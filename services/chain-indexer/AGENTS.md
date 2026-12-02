# services/chain-indexer

Rust service that turns Solana program events into signed deliveries for payments-core and agent-control. Platform infrastructure with no business logic.

## Rules

- Ingest Helius webhooks first; Yellowstone gRPC is post-MVP.
- Decode events from inner instructions (`emit_cpi`) using the Codama types in `clients/`. Do not parse logs when inner-instruction data exists.
- Every delivered payload validates against `contracts/events/*.schema.json`.
- Deliver at both `confirmed` and `finalized`, with an HMAC signature, retries, and a dedupe key of signature plus instruction index.
- Consumers must tolerate duplicates; the indexer guarantees at-least-once, never exactly-once.
- Never log webhook secrets.

## Tests

- `cargo test -p chain-indexer` with recorded transaction fixtures.
