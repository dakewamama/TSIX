# 0030. Capstone chain event ingestion

- Status: Proposed
- Date: 2026-12-03
- Issue: #68 (IX-01)
- Deciders: Dake, Alex, Jeremy
- Supersedes: none

## Context

The deployed capstone emits Anchor events in program logs. Both events are in its Anchor IDL, but the existing Codama Rust renderer omits event layouts. The indexer needs records that carry on-chain facts without supplying business identifiers or a settlement verdict.

## Decision

Receive Helius raw JSON-parsed webhooks with a configured Authorization value. Use Axum, Tokio and Serde for HTTP and JSON. Generate Borsh layouts and discriminator constants from the existing Codama event nodes. Use Base58 for inner instruction data and Base64 for Anchor log data.

Prefer capstone Anchor event CPI instructions when they are present. For the deployed log format, attribute each data log to the active program invocation and discard events from failed invocations. Record the configured cluster, program, transaction signature, slot and source position for each decoded event.

## Alternatives considered

| Option | Tradeoff |
|---|---|
| Import the Anchor program crate into the indexer | Adds on-chain dependencies and bypasses the shared generated client. |
| Require an on-chain event migration | Requires a new deployment to index future events and still leaves historical log events. |
| Use Helius enhanced transactions | Gives up the raw transaction metadata required to attribute Anchor events. |

## Consequences

- IX-01 decodes the webhook batch and exposes the records for integration. IX-02 handles consumer registration, signing and durable delivery. IX-03 handles backfill.
- Consumers can distinguish these decoded records from a verified service execution receipt.
- The decoder accepts only the configured test network. Fixture transactions can be replayed locally without a Helius account.
