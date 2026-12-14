# Emergency Pause Drill (Devnet)

Step-by-step rehearsal for halting TSIX payment and agent execution on Solana devnet, revoking an agent's on-chain Swig role, verifying immediate refusal, and safely resuming with a verified audit chain.

Live devnet transactions and Fly.io scaling commands are human-only operations (see `AGENTS.md`). Run this drill on Solana devnet only (genesis hash `EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`), never mainnet.

## Prerequisites

- Devnet Swig agent already provisioned via `mise run deploy:swig-agent` with its public record in `deploy/devnet/swig-agent.json` and root authority key in `.keys/devnet/swig-<org>-<agent>-root.json`.
- Target services running against devnet (`tsix-payments-core`, `tsix-agent-control`, `tsix-chain-indexer` on Fly.io, or local devnet processes).
- Operator access to `fly` CLI, Agave CLI (`solana`), `cargo`, and `AGENT_CONTROL_DATABASE_URL` for `mise run audit:verify`.
- A test merchant API key ID on `payments-core` for the halt check.

Verify the target RPC is devnet before executing any step:

```sh
solana genesis-hash --url https://api.devnet.solana.com
# Expected: EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG
```

## Phase A: Halt New Payments and Executions

### 1. Halt Payments Core write ingress

For a targeted merchant pause, revoke the active write key so no new payment intents can be created while read/reconciliation traffic continues:

```sh
fly ssh console --app tsix-payments-core -C "/payments-core key revoke <merchant-id> <key-id>"
```

For a full service-wide pause during an active platform incident, scale `tsix-payments-core` to zero machines so new `POST /v1/payment-intents` requests stop immediately:

```sh
fly scale count 0 --app tsix-payments-core
```

Keep `tsix-chain-indexer` running during the pause so already-broadcast transactions continue to be observed and persisted for reconciliation.

### 2. Halt Agent Control execution ingress

For a platform-wide agent pause, stop `tsix-agent-control` execution traffic or revoke the compromised Turnkey P-256 API key in the customer Turnkey sub-organization (see `docs/runbooks/secrets-management.md`). For an agent-scoped pause, proceed directly to Phase B to revoke the agent's on-chain Swig role while keeping `agent-control` online to verify refusal.

## Phase B: Revoke Agent Swig Role on Devnet

On-chain state is authoritative (ADR 0007, ADR 0015). Off-chain pauses do not stop a compromised agent key from submitting transactions directly to Solana; revoking the Swig role enforces the halt on chain.

1. Read the Swig address, role ID (default `1`), and authority addresses from `deploy/devnet/swig-agent.json`.
2. Encode the Swig `RemoveAuthorityV1` instruction using the `swig-encode` helper binary in `services/agent-control/src/bin/swig-encode.rs`, specifying `role_to_remove: 1`, and submit the transaction signed by the Swig root authority keypair (`.keys/devnet/swig-<org>-<agent>-root.json`) against `https://api.devnet.solana.com`.
3. Wait for `finalized` commitment on devnet and confirm the transaction succeeded:

```sh
solana confirm -v <revocation-signature> --url https://api.devnet.solana.com
```

Note on delegated agents (AC-09): revoking a parent agent's Swig role immediately zeroes the effective budget and denies inspections for all child agents that delegate from that parent.

## Phase C: Verify Immediate Refusal

Confirm both products refuse new spend immediately after pause and revocation.

### 1. Verify Agent Control inspection refusal

Send a signed `POST /v1/organizations/{organization_id}/agents/{agent_id}/inspections` request for the revoked agent:

```sh
# Using the agent's signed request helper or SDK against Agent Control
curl -i -X POST \
  "https://tsix-agent-control.fly.dev/v1/organizations/<org>/agents/<agent>/inspections" \
  -H "Content-Type: application/json" \
  -H "X-TSIX-Timestamp: <unix-ts>" \
  -H "X-TSIX-Signature: <ed25519-sig>" \
  -d '<signed-inspection-payload>'
```

Expected result:

- The inspection response denies the transaction with denial code `policy_revoked` (or `policy_closed` if the Swig account was closed).
- No execution proceeds.

### 2. Verify Agent Control budget refusal

Send a signed `GET /v1/organizations/{organization_id}/agents/{agent_id}/budget` request:

- Expected result: `remaining` is `"0"` for every mint, while previously finalized `settled` and `unresolved` amounts remain visible for reconciliation.

### 3. Verify Payments Core refusal

Send a request with the revoked merchant API key to `POST /v1/payment-intents`:

- Expected result: HTTP `401 Unauthorized` (or connection refused / 503 if `tsix-payments-core` was scaled to zero).

## Phase D: Safe Resume and Audit-Chain Verification

Never resume traffic while unresolved transfers exist or before root cause is contained.

### 1. Reconcile in-flight state

- Check `chain-indexer` logs and delivery queue to verify every transaction broadcast before the pause reached `finalized` status or expired.
- Confirm zero ambiguous transfers remain in `payments-core` or `agent-control`.

### 2. Restore authority and service capacity

- If `tsix-payments-core` was scaled to zero, scale back to the desired machine count and verify health:

```sh
fly scale count 1 --app tsix-payments-core
curl -fsS https://tsix-payments-core.fly.dev/healthz
curl -fsS https://tsix-payments-core.fly.dev/readyz
```

- Issue a fresh merchant API key if the old one was revoked (`payments-core key issue <merchant-id> test intents:read intents:write`).
- To restore the agent on devnet, add a new Swig role with a fresh agent authority key (or run `mise run deploy:swig-agent` for a new agent record), update `AGENT_CONTROL_SWIG_BINDINGS`, and re-register the replacement request key.
- Verify `GET /v1/organizations/{organization_id}/agents/{agent_id}/budget` returns the expected devnet limit and `POST /v1/organizations/{organization_id}/agents/{agent_id}/inspections` evaluates normally.

### 3. Verify the Agent Control audit chain

Run the hash-chain verifier (ADR 0032) against the organization's database before closing the drill:

```sh
AGENT_CONTROL_DATABASE_URL="<agents-db-uri>" mise run audit:verify -- <organization_id>
```

Expected output (exit code 0):

```text
Verified <N> audit events.
```

If `audit:verify` exits non-zero, do not resume normal operations; escalate immediately as SEV-1 under `docs/runbooks/incident-response.md`.

## Drill Evidence Checklist

Record the following non-secret evidence in the drill ticket after completion:

- Date, operator, and verified devnet genesis hash (`EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`).
- Revocation transaction signature on devnet (`finalized`).
- Observed `policy_revoked` denial from `POST /v1/organizations/{organization_id}/agents/{agent_id}/inspections` and `remaining: "0"` from `GET .../budget`.
- Observed HTTP `401` (or halt status) from `payments-core`.
- Exact `mise run audit:verify -- <organization_id>` output showing verified event count.
