# Incident Response Runbook

Operational procedures for triaging, containing, and recovering from production and devnet incidents across `payments-core`, `agent-control`, `chain-indexer`, and `mcp-server`.

All live commands target Solana devnet or localnet, never mainnet. On-chain finalized state is always authoritative (ADR 0007).

## Severity Levels

| Severity | Criteria | Initial Response | Escalation / Actions |
|---|---|---|---|
| **SEV-1 (Critical)** | Active secret or key compromise, unauthorized on-chain spend, double-settlement, ledger vs. chain divergence, broken audit hash chain (`audit:verify` failure), or full payment/agent outage | Immediate (under 15 min) | Declare Incident Commander (IC), execute `docs/runbooks/pause-drill.md` containment, rotate compromised keys per `docs/runbooks/secrets-management.md` |
| **SEV-2 (High)** | Degraded finality ingestion in `chain-indexer`, elevated webhook delivery exhaustion, single-service outage with no fund loss, or stuck reconciliation queue | Under 30 min | Assign IC, halt affected retries, inspect RPC/Postgres/Fly health, drain backlog once root cause is fixed |
| **SEV-3 (Medium)** | Non-critical telemetry or tracing outage, single-merchant webhook endpoint returning 5xx, or transient devnet RPC lag within bounds | Next business day | Track in GitHub issue, notify affected merchant if applicable, fix in normal PR workflow |

### Roles

- **Incident Commander (IC):** Owns severity classification, pause/resume decisions, and timeline log.
- **Operator:** Executes containment, Fly.io / devnet commands, and key rotations (human-only for live deploys and keys).
- **Communications Lead:** Updates internal stakeholders and affected merchants/organizations without leaking secrets or PII.

## Triage Checklist: Unresolved or Ambiguous Transfers

Hard rule from `AGENTS.md`: **never report a timed-out or unresolved transfer as failed, and never retry an ambiguous payment on another provider or rail until it is reconciled against finalized on-chain state.**

1. **Freeze retries:** Confirm no caller, worker, or operator is re-submitting the payment with a new `Idempotency-Key`. Reusing the original `Idempotency-Key` is safe; generating a new one risks double-spend.
2. **Locate the transaction signature:** Inspect the payment intent or execution record and pull the submitted Solana transaction signature and blockhash `lastValidBlockHeight`.
3. **Query finalized chain state on devnet:**

```sh
solana confirm -v <tx-signature> --url https://api.devnet.solana.com
```

   Also check `getSignatureStatuses` with `searchTransactionHistory: true` and compare current finalized block height against `lastValidBlockHeight`.
4. **Classify outcome strictly from chain state:**
   - **Finalized and succeeded:** The transfer settled on chain. Do not retry. Verify `chain-indexer` emitted the finalized event to `POST /internal/chain-events` on the owning consumer (`payments-core` or `agent-control`). If delivery stalled, replay the finalized event rather than mutating balances manually.
   - **Finalized with on-chain error:** The transaction failed deterministically on chain. Record the terminal error from finalized status before allowing any new attempt.
   - **Not found and block height <= `lastValidBlockHeight`:** The transaction is still **unresolved**. Keep it in unresolved state and keep `unresolved` budget exposure reserved. Wait until the blockhash expires and re-verify before taking action.
   - **Not found and finalized block height > `lastValidBlockHeight`:** The blockhash expired without landing. Only now is it safe to mark the attempt expired and permit a fresh retry.
5. **Verify mirror consistency:** Confirm `payments-core` ledger balances and `agent-control` `settled`/`unresolved` budget fields match finalized on-chain token account state.

## Fork Reversal and Reconciliation Break Handling

Off-chain records are mirrors of Solana finalized state (ADR 0007). A fork reversal occurs if an upstream watcher reports a `processed` or `confirmed` slot that is later rolled back before `finalized`.

1. **Contain immediately:** Pause affected merchant payouts or agent executions (`docs/runbooks/pause-drill.md`) so downstream state does not compound on an unfinalized observation.
2. **Verify indexer finality boundary:** Confirm `chain-indexer` only advances cursors and emits settled chain events at `finalized` commitment. Check `fly logs --app tsix-chain-indexer` for Helius webhook errors, duplicate slot deliveries, or cursor regressions.
3. **Compare chain vs. database:**
   - Query the authoritative on-chain token accounts (`spl-token account-info --address <account> --url https://api.devnet.solana.com`) and Swig role state.
   - Compare against `payments-core` payment intent / ledger tables and `agent-control` commitment records.
4. **Reconcile idempotently:**
   - Replay missing finalized events through `POST /internal/chain-events` (consumer inboxes in `payments-core` and `agent-control` deduplicate by event ID per ADR 0034).
   - Never delete or overwrite audit rows; append compensating reconciliation entries with the finalized transaction signature as evidence.
5. **Verify before resuming:** Confirm zero unexplained delta between finalized on-chain state and both product databases, then follow Phase D of `docs/runbooks/pause-drill.md`.

## Key Compromise Containment

Treat any suspected leak of a private key, signing secret, bearer token, or database credential as **SEV-1**.

1. **Identify compromised credential class and contain immediately:**
   - **Swig agent authority key:** Revoke the role on devnet immediately via `RemoveAuthorityV1` (`docs/runbooks/pause-drill.md`, Phase B) and confirm `POST /v1/organizations/{organization_id}/agents/{agent_id}/inspections` returns `policy_revoked`.
   - **Turnkey P-256 API key:** Delete the compromised API key from the non-root agent user in Turnkey and rotate to a new P-256 key (`docs/runbooks/secrets-management.md`).
   - **Ed25519 agent request key (`TSIX_AGENT_REQUEST_KEY_FILE`):** Replace the registered public key in `agent-control` and destroy the leaked key file.
   - **Merchant API key (`TSIX_PAYMENTS_READ_TOKEN` or write key):** Revoke immediately via `payments-core key revoke <merchant-id> <key-id>`.
   - **Internal chain-event HMAC secret (`CHAIN_INDEXER_*_SECRET` / `*_CHAIN_EVENT_SECRET`):** Rotate the compromised pair on Fly immediately; verify the other product's distinct secret was not exposed.
   - **Helius webhook auth (`CHAIN_INDEXER_WEBHOOK_AUTHORIZATION`):** Rotate in Helius devnet dashboard and `tsix-chain-indexer` Fly secrets simultaneously.
   - **Webhook encryption key (`PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY`) or Postgres URLs:** Rotate DB roles, re-encrypt stored merchant webhook secrets, and rotate all merchant endpoint `whsec_<base64>` secrets if ciphertext and key were both exposed.
2. **Audit unauthorized activity:** Inspect finalized Solana devnet transactions for the affected wallet/Swig account and query `agent-control` and `payments-core` logs for requests made during the exposure window.
3. **Verify containment:** Confirm all revoked credentials return HTTP `401` or `policy_revoked` before reopening traffic.

## Post-Incident Audit Trail Steps

Complete these steps before closing any SEV-1 or SEV-2 incident:

1. **Verify the hash-chained audit log** for every affected organization (ADR 0032):

```sh
AGENT_CONTROL_DATABASE_URL="<agents-db-uri>" mise run audit:verify -- <organization_id>
```

   Record the verified event count and timestamp. Any verification failure means the database snapshot was tampered with or corrupted and requires forensic investigation.
2. **Preserve immutable evidence:** Archive redacted service logs (`fly logs`), finalized devnet transaction signatures, reconciliation queries, and key revocation timestamps. Scrub all secrets, tokens, and PII before attaching evidence to tickets.
3. **Publish a blameless postmortem** within 48 hours covering:
   - Incident summary, severity, and exact timeline (UTC).
   - Root cause and contributing factors.
   - Impact (affected organizations, merchants, and any unresolved/reconciled transfers).
   - Action items filed as tracked GitHub issues (preventive code/test changes, monitoring, or runbook updates).
4. **Update runbooks and tests:** If the incident exposed a missing check or unclear procedure, update `docs/runbooks/` and `tools/scripts/test/runbooks-secrets.test.mjs` in a follow-up PR.
