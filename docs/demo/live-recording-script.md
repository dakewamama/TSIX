# TSIX Live Demo Recording Script (2:15 Target Runtime)

Shot-by-shot production script for recording the TSIX platform and agent controls demo video, followed by the human operator checklist for final Fly.io deployments and the devnet emergency pause drill.

- **Target Runtime**: `2:15` (`135 seconds`, strictly inside the `2:00` to `2:30` window)
- **Cluster**: Solana Devnet (`EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`)
- **Settlement Program (`tsix_payments`)**: `9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1`
- **Swig Policy Program**: `swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`
- **Canonical USDC Devnet Mint**: `4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU`

---

## Pre-Recording Setup Checklist

### 1. Display, Audio, and Desktop Hygiene

- [ ] Set capture display resolution to `1920x1080` at `60 fps` (`100%` or `125%` OS scaling so text renders sharply at 1080p).
- [ ] Set terminal font to `18-20pt` monospace with high contrast (dark background, bright white/cyan foreground) and disable cursor blink if distracting.
- [ ] Enable OS Do Not Disturb / Focus Assist, hide desktop icons, auto-hide or clean the taskbar, and hide the browser bookmarks bar.
- [ ] Confirm zero `.keys/`, `.env`, Turnkey API key files, or Fly secret tokens are open in any visible editor tab or shell history.
- [ ] Shorten the active shell prompt (for example `export PS1="tsix$ "` in WSL bash) so commands never wrap awkwardly at `18-20pt`.

### 2. Background Prep (Do Not Record)

Start the static landing page preview server in a background terminal tab (leave running off-screen):

```bash
cd /mnt/d/Web3/Turbin3/Capstone/TSIX
pnpm --filter @tsix/landing build && pnpm --filter @tsix/landing preview
```

Pre-verify the Turnkey HSM smoke binary compiles cleanly and environment variables are exported in **Terminal 1** before rolling camera (so `cargo run` executes without a compile stall on camera):

```bash
cd /mnt/d/Web3/Turbin3/Capstone/TSIX
mise exec -- cargo build -p agent-control --locked --example turnkey_policy_smoke
```

If running the live Turnkey check in Shot 4, export the non-secret test identifiers and temporary key file path in **Terminal 1**, then clear the screen (`clear`):

```bash
export TURNKEY_TEST_SUBORG="<turnkey-devnet-suborg-id>"
export TURNKEY_TEST_USER="<turnkey-nonroot-user-id>"
export TURNKEY_TEST_WALLET="<turnkey-devnet-wallet-pubkey>"
export TURNKEY_TEST_PROGRAM="swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB"
export TURNKEY_TEST_API_KEY_FILE="/tmp/turnkey-devnet-p256.key"
export TURNKEY_TEST_DEVNET_BLOCKHASH="$(solana blockhash --url https://api.devnet.solana.com | awk '/Blockhash:/ {print $2}')"
clear
```

### 3. Exact Windows to Stage Before Pressing Record

1. **Terminal 1** (maximized to `1920x1080`, clean buffer after `clear`, working directory `/mnt/d/Web3/Turbin3/Capstone/TSIX`): dedicated to `node tools/scripts/demo-platform.mjs`, Turnkey HSM policy verification, and the test suite run.
2. **Browser Window (Maximized, 2 Tabs Only)**:
   - **Browser Tab 1 (Active at `0:00`)**: Static landing page preview at `http://localhost:4321/` (`pnpm --filter @tsix/landing preview`), scrolled to the top Hero section.
   - **Browser Tab 2**: Solana Explorer Devnet showing `tsix_payments` program `9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1` at `https://explorer.solana.com/address/9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1?cluster=devnet`.

---

## Timecoded Shot-by-Shot Script (Total: 2:15 / 135s)

| Shot | Timecode | Duration | Active Window | Focus |
|---|---|---|---|---|
| 1 | `0:00-0:15` | `15s` | Browser Tab 1 -> Tab 2 | Hook, Landing Hero, isolated two-service architecture, Devnet program proof |
| 2 | `0:15-0:40` | `25s` | Terminal 1 | Flow A: Direct USDC merchant payment, idempotency, zero-sum ledger |
| 3 | `0:40-1:05` | `25s` | Terminal 1 | Flow B: Cross-mint USDT->USDC routing + HTTP `409` fail-closed guard |
| 4 | `1:05-1:30` | `25s` | Terminal 1 | Live Turnkey HSM policy (`Swig` signed vs `Memo` 403 rejected) + Swig on-chain limits |
| 5 | `1:30-2:00` | `30s` | Terminal 1 | Flow C: AI agent budget refusal, Ed25519 approval handoff, merchant settlement |
| 6 | `2:00-2:15` | `15s` | Terminal 1 -> Browser Tab 1 | Automated verification summary (`749` tests across 5 suites) + closing hold |

---

### Shot 1 (`0:00-0:15` | 15s): Intro Hook, Landing Hero, and Architecture Boundary

- **Active Window**: Browser Tab 1 (`http://localhost:4321/`), then quick 3-second switch to Browser Tab 2 (`Solana Explorer Devnet`).
- **Pre-Stage Command (already running in background)**:
  ```bash
  pnpm --filter @tsix/landing preview
  ```
- **On-Camera Action**:
  1. `0:00-0:05`: Start on the `@tsix/landing` Hero section at `http://localhost:4321/`. Keep the cursor still for 3 seconds.
  2. `0:05-0:11`: Smoothly scroll down to the Architecture diagram showing **Payments Core** (`payments` DB) and **Agent Control** (`agents` DB) communicating strictly over public HTTP contracts and canonical Solana payment references.
  3. `0:11-0:15`: Click **Browser Tab 2** to show the deployed `tsix_payments` program `9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1` live on Solana Devnet.
- **Optional Voiceover**:
  > "TSIX is non-custodial stablecoin payment infrastructure and policy-enforced AI agent spend control on Solana. Payments Core settles merchant intents with a double-entry ledger, while Agent Control enforces Turnkey HSM and on-chain Swig limits across isolated databases."
- **On-Screen Caption / Lower-Third**:
  - `TSIX: Non-Custodial Stablecoin Payments + Policy-Enforced Agent Spend on Solana Devnet`
- **Editing Cues**:
  - **Zoom (`0:06-0:10`)**: `115%` push-in on the Architecture boundary between `Payments Core (payments DB)` and `Agent Control (agents DB)`.
  - **Callout Overlay (`0:11-0:15`)**: `tsix_payments Devnet Program: 9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1 (Zero Client JS Landing)`.
  - **Silent-Viewer Hold**: Hold static for `3 full seconds` on the Architecture diagram (`0:07-0:10`) and `3 full seconds` on the Solana Explorer address header (`0:12-0:15`).

---

### Shot 2 (`0:15-0:40` | 25s): Flow A - Direct Merchant Stablecoin Payment

- **Active Window**: Terminal 1.
- **Copy-Paste Command**:
  ```bash
  node tools/scripts/demo-platform.mjs
  ```
- **What to Highlight in Terminal Output**:
  ```text
  === TSIX Platform Demo: Flows A, B and C ===
  Payments Core: http://127.0.0.1:<port> (db: payments)
  Agent Control: http://127.0.0.1:<port> (db: agents)

  --- Flow A: Direct Merchant Stablecoin Payment ---
  Intent <intent_id> (1500000 base units USDC)
  Route: solana-direct (direct) via 9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1
  Status: succeeded (revision 3), signature: <signature>
  Ledger batches: 2, zero-sum balanced: true
  ```
- **Key Technical Points Shown**:
  - Two isolated loopback servers start with separate `payments` and `agents` state stores.
  - Merchant creates a `1500000` base-unit (`1.50 USDC`) intent on devnet mint `4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU`; replaying `Idempotency-Key: idem-demo-flow-a-001` deduplicates cleanly.
  - Standard-Webhook-signed `confirmed` and `finalized` chain events advance revision `1 -> 2 -> 3` (`succeeded`), posting two integer base-unit double-entry ledger batches (`payer_clearing -> merchant_pending + fees`, then `merchant_pending -> merchant_available`) summing to zero.
- **Optional Voiceover**:
  > "Running demo-platform boots isolated Payments Core and Agent Control services. In Flow A, a merchant creates an idempotent 1.5 USDC intent routed to our devnet settlement program. Signed confirmed and finalized chain events advance the intent to succeeded with two zero-sum double-entry ledger batches."
- **On-Screen Caption / Lower-Third**:
  - `Flow A: Idempotent USDC Intent -> Direct Solana Settlement -> Zero-Sum Double-Entry Ledger`
- **Editing Cues**:
  - **Zoom (`0:22-0:38`)**: Crop/zoom `130%` onto the top `--- Flow A: Direct Merchant Stablecoin Payment ---` block so mobile/1080p viewers read every line without squinting.
  - **Callout Overlay (`0:28-0:38`)**: Highlight `9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1` and `Ledger batches: 2, zero-sum balanced: true`.
  - **Silent-Viewer Hold**: Hold camera steady with no mouse movement from `0:34-0:40` (`6s` static hold on the Flow A block).

---

### Shot 3 (`0:40-1:05` | 25s): Flow B - Cross-Mint Routing + HTTP 409 Fail-Closed Guard

- **Active Window**: Terminal 1 (panning/focusing down to the `Flow B` section of `node tools/scripts/demo-platform.mjs`, or running the standalone Flow B JSON inspector below for deeper detail).
- **Optional Standalone Inspector Command (if showing raw HTTP 409 + quote JSON)**:
  ```bash
  node --input-type=module -e 'import { runPlatformDemo } from "./tools/scripts/demo-platform.mjs"; const r = await runPlatformDemo({ silent: true }); console.log(JSON.stringify({ intentId: r.flowB.intentId, failoverBlockedStatus: r.flowB.failoverBlockedStatus, failoverBlockedCode: r.flowB.failoverBlockedCode, selectedProvider: r.flowB.selectedProvider, quote: r.flowB.quote, status: r.flowB.status, ledgerBalanced: r.flowB.ledgerBalanced }, null, 2));'
  ```
- **What to Highlight in Terminal Output**:
  ```text
  --- Flow B: Routed Cross-Mint Settlement (USDT -> USDC) ---
  Intent <intent_id>: payer pays USDT mirror, merchant settles 2000000 USDC
  Failover while unresolved: HTTP 409 (failover_blocked)
  Selected quote: JupiterV2 out_amount=2005000 >= required=2000000
  Status: succeeded (revision 3), signature: <signature>
  Ledger batches: 2, zero-sum balanced: true
  ```
- **Key Technical Points Shown**:
  - Payer supplies the devnet `USDT` mirror mint while the merchant demands `2000000` base units of `USDC`.
  - When the first route attempt enters `unresolved` state (simulating an ambiguous RPC broadcast), immediate failover is rejected fail-closed with `HTTP 409 (failover_blocked)` to prevent double-spend or duplicate settlement.
  - Only after explicit reconciliation (`blockhash_expired_not_landed`) marks attempt 1 `failed` does the router rank quotes, reject under-minimum quotes, select `JupiterV2` (`out_amount >= 2000000`), and settle cleanly.
- **Optional Voiceover**:
  > "In Flow B, the payer pays devnet USDT while the merchant settles 2 USDC. When an initial broadcast is ambiguous, failover is blocked fail-closed with HTTP 409 so TSIX never double-routes an unresolved transfer. After reconciliation confirms expiry, the router selects a verified JupiterV2 quote above required output and settles."
- **On-Screen Caption / Lower-Third**:
  - `Flow B: Cross-Mint USDT -> USDC | HTTP 409 Fail-Closed Unresolved Guard | JupiterV2 Quote Check`
- **Editing Cues**:
  - **Zoom (`0:46-1:03`)**: `135%` zoom centered on `Failover while unresolved: HTTP 409 (failover_blocked)` and `Selected quote: JupiterV2`.
  - **Callout Overlay (`0:48-0:58`)**: `Ambiguous Broadcast -> HTTP 409 failover_blocked (Zero Double-Pay Risk)`.
  - **Silent-Viewer Hold**: Keep the Flow B block stationary from `0:59-1:05` (`6s` hold).

---

### Shot 4 (`1:05-1:30` | 25s): Live Turnkey HSM Policy Enforcement + Swig On-Chain Limits

- **Active Window**: Terminal 1.
- **Copy-Paste Commands**:
  ```bash
  TURNKEY_TEST_DEVNET_BLOCKHASH="$(solana blockhash --url https://api.devnet.solana.com | awk '/Blockhash:/ {print $2}')" \
    mise exec -- cargo run -p agent-control --locked --example turnkey_policy_smoke
  ```
  Followed immediately by printing the provisioned devnet Swig wallet and token limit record:
  ```bash
  node -e 'const s = JSON.parse(require("node:fs").readFileSync("deploy/devnet/swig-agent.json","utf8")); console.log({ cluster: s.cluster, swigProgram: s.swigProgram, swig: s.swig, roleId: s.roleId, limit: s.limit, binding: s.binding });'
  ```
- **What to Highlight in Terminal Output**:
  ```text
  Turnkey signed the allowlisted transaction and rejected the foreign-program transaction.
  {
    cluster: 'devnet',
    swigProgram: 'swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB',
    swig: '5o5GaQKXVPj1hX7FDht4tQgXWBRDrJ97NmYXahD1h5Po',
    roleId: 1,
    limit: { kind: 'token_limit', amount: '25000000', windowSlots: null },
    binding: 'acme/worker=5o5GaQKXVPj1hX7FDht4tQgXWBRDrJ97NmYXahD1h5Po#1@DMdrXnBaUCGiBwaS6ZtBeZtY1LaVgzf5WpEqmu5jhAFB'
  }
  ```
- **Key Technical Points Shown**:
  - Two identical sign-only devnet transactions differing only in target program ID are sent to Turnkey HSM: the allowlisted Swig program (`swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`) is signed, while the foreign Memo program (`MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr`) is denied by Turnkey policy (`HTTP 403 -> SignerError::Rejected`). Neither transaction is broadcast.
  - On chain, Swig wallet `5o5GaQKXVPj1hX7FDht4tQgXWBRDrJ97NmYXahD1h5Po` enforces `roleId: 1` `token_limit: 25000000` (`25.00` tokens), refusing over-limit spend (`3011`), authority tampering (`43`), foreign mints (`3006`), and revoked roles (`12`).
- **Optional Voiceover**:
  > "Agent keys are protected by two independent enforcement layers. First, live Turnkey HSM policy signs our allowlisted Swig program transaction and rejects a foreign Memo program instruction with HTTP 403 inside the enclave. Second, the devnet Swig wallet enforces role-scoped token limits directly on chain."
- **On-Screen Caption / Lower-Third**:
  - `Defense in Depth: Turnkey HSM Enclave Policy (Memo 403 Denied) + On-Chain Swig Token Limit`
- **Editing Cues**:
  - **Zoom (`1:10-1:28`)**: `130%` zoom covering both the `Turnkey signed the allowlisted transaction...` output line and the `swig-agent.json` summary object.
  - **Callout Overlay (`1:13-1:27`)**: `Layer 1: Turnkey HSM (Swig Allowed | MemoSq4g... HTTP 403 Denied)` / `Layer 2: Swig On-Chain Role #1 Cap (25,000,000 base units)`.
  - **Silent-Viewer Hold**: Hold static on both outputs from `1:23-1:30` (`7s` hold).

---

### Shot 5 (`1:30-2:00` | 30s): Flow C - AI Agent Pays TSIX Merchant with Ed25519 Approval Handoff

- **Active Window**: Terminal 1 (focusing on the `Flow C` and `Summary` sections from `demo-platform.mjs`, or running the clean Flow C execution block below).
- **Copy-Paste Command**:
  ```bash
  node tools/scripts/demo-platform.mjs | sed -n '/--- Flow C:/,$p'
  ```
- **What to Highlight in Terminal Output**:
  ```text
  --- Flow C: AI Agent Pays TSIX Merchant with Approval Handoff ---
  Agent budget: remaining=10000000, auto_approve_limit=1000000
  Over-limit refusal: outcome=denied (amount_exceeds_hard_limit)
  Approval handoff: <approval_id> -> approved (Ed25519 co-signed)
  Execution: <execution_id>, signCount=1, signature=<signature>
  Merchant intent <intent_id>: status=succeeded, revision=3
  Ledger batches: 2, zero-sum balanced: true

  === Summary ===
  Flows A, B, C succeeded. Total ledger batches: 6, all balanced to 0: true
  ```
- **Key Technical Points Shown**:
  - Merchant creates a `3500000` (`3.50 USDC`) payment intent on `Payments Core`.
  - AI agent signs requests with `tsix-agent-request-v1` Ed25519 headers (`X-TSIX-Timestamp`, `X-TSIX-Nonce`, `X-TSIX-Signature`).
  - `15000000` (`15 USDC`) spend exceeds the `10000000` hard limit and is refused immediately (`outcome=denied`).
  - `3500000` spend exceeds the `1000000` auto-approve threshold, returning `requires_approval` with a single-use magic link and canonical `terms_hash`.
  - Human owner co-signs `tsix-approval-terms-v1` with Ed25519 (`POST /v1/approvals/{id}/approve`). Agent executes and replays the same `Idempotency-Key` with a fresh nonce: `signCount=1` proves replay never triggers a second signature.
  - Signed chain events settle the merchant intent on `Payments Core` with all `6` ledger batches across Flows A, B, and C summing to `0`.
- **Optional Voiceover**:
  > "In Flow C, an AI agent pays a TSIX merchant invoice. An over-budget 15 USDC attempt is denied immediately. A 3.5 USDC invoice exceeds the 1 USDC auto-approve threshold, pausing for a terms-bound magic link where the human owner co-signs canonical terms with Ed25519. Idempotent replay keeps signCount at 1, and Payments Core settles with all six ledger batches balanced to zero."
- **On-Screen Caption / Lower-Third**:
  - `Flow C: 15 USDC Denied -> 3.5 USDC Terms-Bound Ed25519 Co-Sign -> signCount=1 -> 6/6 Zero-Sum Batches`
- **Editing Cues**:
  - **Zoom (`1:35-1:58`)**: `135%` zoom tightly framing the 9 lines from `--- Flow C:` down to `all balanced to 0: true`.
  - **Callout Overlay (`1:42-1:56`)**: Box around `Approval handoff: ... -> approved (Ed25519 co-signed)`, `signCount=1`, and `Total ledger batches: 6, all balanced to 0: true`.
  - **Silent-Viewer Hold**: Hold completely still from `1:53-2:00` (`7s` hold so silent viewers can read all 6 Flow C lines and the Summary line).

---

### Shot 6 (`2:00-2:15` | 15s): Verification Summary and Closing Hold

- **Active Window**: Terminal 1 (`2:00-2:09`), then cut to Browser Tab 1 Hero (`2:09-2:15`).
- **Copy-Paste Command**:
  ```bash
  node --test tools/scripts/test/demo-platform.test.mjs
  ```
  *(Optional pre-rendered summary line or overlay card citing full `mise run test` verification across the monorepo).*
- **What to Highlight on Screen**:
  - `demo-platform.test.mjs` passing end-to-end assertions (`pass`, `fail 0`).
  - Full workspace verification badge / overlay card (`749` automated tests passing across every stack boundary):
    - **376 Go tests** (`services/payments-core`: intents, routing, HTTP 409 failover guard, double-entry ledger, webhooks)
    - **138 Rust tests** (`services/agent-control`, `services/chain-indexer`, `tsix_payments`, `tsix_agent_payments`, fuzz invariants)
    - **42 TypeScript tests** (generated clients, CLI, static Astro landing, platform & deploy scripts)
    - **156 Python tests** (`sdks/python` client, auth signing, base-unit validation)
    - **37 MCP tests** (Agent Control MCP stdio and OAuth HTTP resource server tools)
- **Optional Voiceover**:
  > "Every boundary in TSIX is backed by automated tests: 376 Go, 138 Rust, 42 TypeScript, 156 Python, and 37 MCP tests, all green against Solana devnet. TSIX gives merchants deterministic stablecoin settlement and gives teams cryptographic control over every dollar an AI agent spends."
- **On-Screen Caption / Lower-Third**:
  - `Verified End-to-End: 376 Go | 138 Rust | 42 TS | 156 Python | 37 MCP Tests Passing`
- **Editing Cues**:
  - **Callout Overlay (`2:02-2:15`)**: Persistent verification bar at bottom: `376 Go  |  138 Rust  |  42 TS  |  156 Python  |  37 MCP  |  Devnet: 9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1`.
  - **Closing Hold (`2:09-2:15`)**: Cut cleanly to Browser Tab 1 (`http://localhost:4321/` Hero) and hold static for `6 seconds` until `2:15` fade-out.

---

## Appendix: Human-Only WSL Deploy and Pause Drill Checklist

All live Fly.io deployments and Solana devnet write operations are human-only (`AGENTS.md`). Run these commands from WSL in `/mnt/d/Web3/Turbin3/Capstone/TSIX` against Solana **devnet** only (never mainnet).

---

### 1. Issue #91: Deploy Backend Services to Fly.io (`payments-core`, `agent-control`, `chain-indexer`)

1. Validate Fly configuration files locally before touching production infrastructure:
   ```bash
   cd /mnt/d/Web3/Turbin3/Capstone/TSIX
   node --test tools/scripts/test/fly-deploy.test.mjs
   ```

2. Set required Fly secrets per app (never commit secret values; `CHAIN_INDEXER_PAYMENTS_CORE_SECRET` and `CHAIN_INDEXER_AGENT_CONTROL_SECRET` must be distinct `whsec_<base64>` secrets with at least 24 decoded bytes):
   ```bash
   # 1) tsix-payments-core (payments DB)
   fly secrets set --app tsix-payments-core \
     PAYMENTS_CORE_DATABASE_URL="<postgres-payments-db-uri>" \
     PAYMENTS_CORE_CHAIN_EVENT_SECRET="whsec_<payments-hmac-base64>" \
     PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY="<32-byte-base64-key>"

   # 2) tsix-agent-control (agents DB)
   fly secrets set --app tsix-agent-control \
     AGENT_CONTROL_DATABASE_URL="<postgres-agents-db-uri>" \
     AGENT_CONTROL_REGISTRY_TOKEN="<operator-bearer-token>" \
     AGENT_CONTROL_CHAIN_EVENT_SECRET="whsec_<agents-hmac-base64>"

   # 3) tsix-chain-indexer (indexer DB)
   fly secrets set --app tsix-chain-indexer \
     CHAIN_INDEXER_DATABASE_URL="<postgres-indexer-db-uri>" \
     CHAIN_INDEXER_WEBHOOK_AUTHORIZATION="<helius-devnet-auth-header>" \
     CHAIN_INDEXER_PAYMENTS_CORE_SECRET="whsec_<payments-hmac-base64>" \
     CHAIN_INDEXER_AGENT_CONTROL_SECRET="whsec_<agents-hmac-base64>"
   ```

3. Deploy all three distroless services from the repository root (`payments-core` runs `/payments-core migrate up` via Fly `release_command`; `agent-control` and `chain-indexer` run SQLx migrations on startup):
   ```bash
   fly deploy --config deploy/fly/fly.payments-core.toml .
   fly deploy --config deploy/fly/fly.agent-control.toml .
   fly deploy --config deploy/fly/fly.chain-indexer.toml .
   ```

4. Run post-deploy health and readiness smoke checks (all four must return HTTP `200`):
   ```bash
   curl -fsS https://tsix-payments-core.fly.dev/healthz
   curl -fsS https://tsix-payments-core.fly.dev/readyz
   curl -fsS https://tsix-agent-control.fly.dev/healthz
   curl -fsS https://tsix-chain-indexer.fly.dev/healthz
   ```

---

### 2. Issue #95: Deploy Static Landing Page (`@tsix/landing`)

`@tsix/landing` ships zero client JavaScript and requires zero Fly secrets or runtime environment variables.

1. Run local static build and deployment config checks:
   ```bash
   cd /mnt/d/Web3/Turbin3/Capstone/TSIX
   node --test tools/scripts/test/landing-deploy.test.mjs
   pnpm --filter @tsix/landing test
   ```

2. **Option A: Deploy to Fly.io (`tsix-landing`)**:
   ```bash
   fly deploy --config deploy/landing/fly.landing.toml .
   curl -fsS https://tsix-landing.fly.dev/healthz
   curl -fsSI https://tsix-landing.fly.dev/
   ```
   Optional custom domain TLS provisioning:
   ```bash
   fly certs create <your-domain> --app tsix-landing
   fly certs show <your-domain> --app tsix-landing
   fly ips list --app tsix-landing
   ```

3. **Option B: Build for Cloudflare Pages Static Upload**:
   ```bash
   pnpm --filter @tsix/landing build && cp deploy/landing/headers.cloudflare apps/landing/dist/_headers
   ```
   *(Publish output directory `apps/landing/dist` with Node `22`).*

---

### 3. Issue #92: Execute Devnet Emergency Pause Drill (`docs/runbooks/pause-drill.md`)

1. **Verify Devnet Cluster Genesis Hash** (abort if output does not match `EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`):
   ```bash
   cd /mnt/d/Web3/Turbin3/Capstone/TSIX
   solana genesis-hash --url https://api.devnet.solana.com
   # Expected: EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG
   ```

2. **Phase A: Halt Payments Core Write Ingress** (keep `tsix-chain-indexer` running so in-flight transactions reconcile):
   ```bash
   # Targeted merchant write-key revocation:
   fly ssh console --app tsix-payments-core -C "/payments-core key revoke <merchant-id> <key-id>"

   # Or full service-wide pause:
   fly scale count 0 --app tsix-payments-core
   ```

3. **Phase B: Revoke Agent On-Chain Swig Role (`role_to_remove: 1`) on Devnet**:
   Read `swig` (`5o5GaQKXVPj1hX7FDht4tQgXWBRDrJ97NmYXahD1h5Po`) and `rootAuthority` (`Ai9xBi7cpv2zkqWbnCi39vH7knkYaCHmSE7Z2GrT42bu`) from `deploy/devnet/swig-agent.json`, encode `RemoveAuthorityV1` via `swig-encode`, sign and submit with `.keys/devnet/swig-acme-worker-root.json`, then confirm `finalized` status:
   ```bash
   # Preview encoded RemoveAuthorityV1 instruction payload from the Rust adapter:
   mise exec -- cargo run --locked -p agent-control --bin swig-encode <<'EOF'
   {
     "kind": "remove_authority_v1",
     "swig": "5o5GaQKXVPj1hX7FDht4tQgXWBRDrJ97NmYXahD1h5Po",
     "payer": "Ai9xBi7cpv2zkqWbnCi39vH7knkYaCHmSE7Z2GrT42bu",
     "acting_authority": "Ai9xBi7cpv2zkqWbnCi39vH7knkYaCHmSE7Z2GrT42bu",
     "acting_role_id": 0,
     "role_to_remove": 1
   }
   EOF

   # After submitting the signed RemoveAuthorityV1 transaction with .keys/devnet/swig-acme-worker-root.json:
   solana confirm -v <revocation-signature> --url https://api.devnet.solana.com
   ```

4. **Phase C: Verify Immediate Refusal Across Both Products**:
   ```bash
   # 1) Agent Control inspection must refuse with denial code "policy_revoked":
   curl -i -X POST \
     "https://tsix-agent-control.fly.dev/v1/organizations/acme/agents/worker/inspections" \
     -H "Content-Type: application/json" \
     -H "X-TSIX-Timestamp: <unix-ts>" \
     -H "X-TSIX-Nonce: <fresh-nonce>" \
     -H "X-TSIX-Signature: <ed25519-sig>" \
     -d '<signed-inspection-payload>'

   # 2) Agent Control budget must report remaining: "0" for every mint:
   curl -i "https://tsix-agent-control.fly.dev/v1/organizations/acme/agents/worker/budget" \
     -H "X-TSIX-Timestamp: <unix-ts>" \
     -H "X-TSIX-Nonce: <fresh-nonce>" \
     -H "X-TSIX-Signature: <ed25519-sig>"

   # 3) Payments Core intent creation with revoked key must return HTTP 401 (or 503/refused if scaled to 0):
   curl -i -X POST "https://tsix-payments-core.fly.dev/v1/payment-intents" \
     -H "Authorization: Bearer <revoked-merchant-api-key>" \
     -H "Content-Type: application/json" \
     -d '{}'
   ```

5. **Phase D: Reconcile, Safe Resume, and Verify the Hash-Linked Audit Chain**:
   Confirm `tsix-chain-indexer` has zero unresolved in-flight deliveries, restore capacity and a fresh Swig agent role, and verify the cryptographic audit chain exits `0`:
   ```bash
   # Restore Payments Core capacity (if scaled to 0) and verify readiness:
   fly scale count 1 --app tsix-payments-core
   curl -fsS https://tsix-payments-core.fly.dev/healthz
   curl -fsS https://tsix-payments-core.fly.dev/readyz

   # Re-provision replacement devnet Swig agent role if needed:
   mise run deploy:swig-agent

   # Verify Agent Control tamper-evident audit chain (must exit 0 with "Verified <N> audit events."):
   AGENT_CONTROL_DATABASE_URL="<postgres-agents-db-uri>" mise run audit:verify -- acme
   ```

6. **Record Non-Secret Drill Evidence in Ticket #92**:
   - [ ] Date, operator, and verified devnet genesis hash (`EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`)
   - [ ] Finalized devnet `RemoveAuthorityV1` revocation transaction signature
   - [ ] Observed `policy_revoked` inspection denial and `remaining: "0"` budget response
   - [ ] Observed `payments-core` HTTP `401` / halt refusal
   - [ ] Exact `mise run audit:verify -- acme` output (`Verified <N> audit events.`)
