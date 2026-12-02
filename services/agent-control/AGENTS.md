# services/agent-control

Rust service for TSIX Agent Controls. Owner: Alex. Design: `docs/architecture/system-design.md` section 6.

## Stack

- Axum, tower, sqlx (Postgres `agents` database), utoipa for the served OpenAPI.
- The served spec must match `contracts/openapi/agent-control.v1.yaml`. Change the contract first.
- Program types come from the Codama clients in `clients/`; never redefine account layouts by hand.

## Rules

- On-chain policy is authoritative. `policy_mirror` is a cache tagged with a slot; re-read over RPC when stale.
- Inspection runs before every signature: decode, mint check, policy pre-check, simulate, verdict. Reject unknown programs. Undecodable operations are outside the enforcement guarantee.
- Policy evaluation and execution are separate steps. An execution receipt references the concrete operation and outcome.
- A timed-out execution is unresolved, not failed.
- Approvals are bound to exact payment terms and carry an expiry.
- This service never holds raw private keys. Signing goes through the signer trait (Turnkey or local dev keypair).
- Talk to payments-core only through its public API with a restricted key.
- Audit events are append-only and hash-chained.
- No `unwrap`/`expect` outside tests and startup. Use `thiserror` for errors and `tracing` for logs; never log keys or request signatures.

## Tests

- `cargo test -p agent-control`. Database tests use the Compose Postgres.
