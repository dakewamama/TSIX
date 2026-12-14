# RS-05 Kora selection gate

- Issue [#37](https://github.com/dakewamama/TSIX/issues/37)
- Proposed decision [ADR 0046](../adr/0046-kora-fee-payer-relayer.md)
- Recorded 2026-12-09

## Provenance

| Component | Version | Pinned source | License |
|---|---|---|---|
| Kora relayer (`kora-cli` / `kora-lib`) | `3.0.0` (tag `v3.0.0`) | [`solana-foundation/kora@22648976`](https://github.com/solana-foundation/kora/tree/22648976aa14f8b1284f5fd427d9e17857ae234f) | MIT |
| Kora TypeScript SDK (`@solana/kora`) | `0.3.0` (tag `ts-sdk-v0.3.0`) | [`solana-foundation/kora@22648976`](https://github.com/solana-foundation/kora/tree/22648976aa14f8b1284f5fd427d9e17857ae234f) | MIT |

Audit baseline documented in `solana-foundation/kora/audits/AUDIT_STATUS.md`: Runtime Verification (`audits/20251119_runtime-verification.pdf`), audited through commit `8c592591debd08424a65cc471ce0403578fd5d5d`. `AUDIT_STATUS.md` notes that commits after `8c592591` (including `v3.0.0` at `22648976`) are unaudited until a new audit or mitigation review updates that record.

Network and program note: Kora is an off-chain JSON-RPC 2.0 relayer service, so it has no on-chain program ID of its own. The harness tested Kora `v3.0.0` against Surfpool (`surfpool 1.5.0`) forked from Solana devnet, including sponsoring transactions against TSIX's deployed devnet capstone program [`8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN`](../capstone/devnet.md) (`tsix_agent_payments`).

## Reproduce

Clone `solana-foundation/kora` at `v3.0.0` and install `@solana/kora@0.3.0` with matching `@solana/kit@8.6.0` packages in temporary directories outside the repository so TSIX lockfiles stay untouched, then run [rs-05-kora.mjs](rs-05-kora.mjs):

```sh
git clone --depth 1 --branch v3.0.0 https://github.com/solana-foundation/kora.git /tmp/kora-rs05
cd /tmp/kora-rs05 && cargo +1.98.1 build --bin kora && cd -

mkdir -p /tmp/kora-rs05-sdk
printf '{"name":"kora-rs05-spike","private":true,"type":"module"}\n' > /tmp/kora-rs05-sdk/package.json
pnpm --dir /tmp/kora-rs05-sdk add @solana/kora@0.3.0 @solana/kit@8.6.0 @solana-program/token@0.18.0 @solana-program/token-2022@0.20.1 @solana-program/system@0.16.0 @solana/kit-plugin-rpc@0.22.0 @solana/kit-plugin-signer@0.19.0 @solana/kit-plugin-instruction-plan@0.19.0

node docs/research/rs-05-kora.mjs --sdk-dir /tmp/kora-rs05-sdk --kora-bin /tmp/kora-rs05/target/debug/kora --url surfpool
```

Toolchain discrepancy: the build command above overrides the toolchain with `cargo +1.98.1`, while Kora `v3.0.0` pins `nightly-2026-07-13` in `rust-toolchain.toml` and its `Dockerfile` builds with `rust:1.97`. This record does not capture which `rustc` produced the `kora` binary used for the evidence below, so the toolchain for the observed run is unconfirmed. The next rerun should record `rustc --version` alongside the results.

The harness accepts `--url surfpool` (default, spawns a local Surfpool fork) or a loopback RPC URL (`127.0.0.1` or `localhost`) and refuses anything else, because it airdrops to the target RPC.

Every Kora refusal is asserted via `assertKoraRefusal` in [rs-05-refusal.mjs](rs-05-refusal.mjs) (exact numeric JSON-RPC error code, `data.error_type`, and expected message substring, or HTTP status code for auth rejections). Regression unit tests for the refusal matcher live in `tools/scripts/test/rs05-refusal.test.mjs`.

## Observed test evidence

Executed via `node docs/research/rs-05-kora.mjs --sdk-dir /tmp/kora-rs05-sdk --kora-bin /tmp/kora-rs05/target/debug/kora --url surfpool` against `kora-cli 3.0.0` (`22648976`) and Surfpool `1.5.0` forked from devnet (`http://127.0.0.1:18997`). **These signatures are local** to the ephemeral Surfpool ledger and cannot be queried on public devnet explorers.

Run environment:
- Kora version: `3.0.0`
- Kora fee payer (`memory` signer): `Hz9PaQUkMuGgavHMrwq58Yw35Ku2yZvAQH6rbrkVYff7`
- Classic SPL test mint (6 decimals): `C8D1R5b965ZU8u197DzwXM9b2uSv6LfraNHJDLrU4TPu`
- Token-2022 test mint (6 decimals): `8VfBgfTEutW2t7nM9EpimmYvK6VMQ2nQPs1Kwau5K9zD`
- Zero-SOL user wallet: `HV8hC4NJbAZoVQ5XApjV93t2sHga9QtJSj9wRrKcTYE9` (`0` lamports throughout)
- Merchant wallet: `5GjsznPLACW5vndJ6cVehm2SDbTZ8b4kYVBas3u9SKTG`

| Check | Mode | Outcome | Observed signature or refusal |
|---|---|---|---|
| Gasless SPL `TransferChecked` (`25000000`, `signAndSendTransaction`) | `free` | Pass | `5o57pSJVsPuaKhkmaC9GYH9YC2osSoSCbYgf7Aw8KoXk9QESzCbBmgqAGWb18ahiQBF1HjSFXeK7QcaMd4ZFvJWj` (Kora paid `10000` lamports for 2 signers; user stayed at `0` lamports; merchant `+25000000`) |
| Sign-only `signTransaction` (`10000000`) + caller RPC broadcast | `free` | Pass | `4SGb7tmwipA3ymXj1Y9EtAMfbDaHP6Vzw8MaPASbhDcftNZdeu6xqKWtC2hNHekXTGfoEhTtdyp8bsu49tY1HXrL` (`lighthouse_assertion_added=false`; merchant reached `35000000`; user stayed at `0` lamports) |
| Gasless Token-2022 `TransferChecked` (`15000000`, `signAndSendTransaction`) | `free` | Pass | `3Mk8bwFVcLPdccx6KY9tZKuUJDrQk5qx2MBydp8T9cdBurpHxMMyzmPqQiZZkmY6Rz9awNyobaKZ7PdUyMNj97KQ` (merchant `+15000000`; user stayed at `0` lamports) |
| `tsix_agent_payments` `register_agent` + `execute_payment` (`5000000`) with Kora fee payer | `free` | Pass | `registerSig=3rtofFWBbQFHbPcjTbt48uaEF9UVrnfMq8nC6w7nxFxEx5J9szHLz36ifgZJgqFeLbEwrsBykFYjsdRv6XzKSBuq`, `executeSig=5Bbvw6fv56TKdkhJmpfAPEwW2jtdbDnwauYtCYcXeHLHs3suWdLJf7sHiCmM8ap6PRwSh8WSHmvALrbyay7yxSKW`, receipt `6AGRV11v6ucWrZka62mG3ZKJeJ92wyXxbUDfdsVKnuK1` (`agent` stayed at `0` lamports) |
| Unallowlisted program (`MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr`) | `free` | Refused | `-32000` (`InvalidTransaction`): `Program MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr is not in the allowed list` |
| Fee-payer SOL drainage (`SystemProgram::Transfer` from Kora signer) | `free` | Refused | `-32000` (`InvalidTransaction`): `Fee payer cannot be used for 'System Transfer'` |
| Fee-payer ATA creation (`CreateAssociatedTokenAccount` funded by Kora) | `free` | Refused | `-32000` (`InvalidTransaction`): `Fee payer cannot fund ATA creation (Create or CreateIdempotent)` |
| Fee-payer SPL token drainage (`TransferChecked` with Kora authority) | `free` | Refused | `-32000` (`InvalidTransaction`): `Fee payer cannot be used for 'SPL Token Transfer'` |
| Priority fee over `max_priority_fee_lamports` (`203000 > 50000`) | `free` | Refused | `-32000` (`InvalidTransaction`): `Priority fee 203000 exceeds maximum allowed 50000` |
| Missing user signature on `signAndSendTransaction` | `free` | Refused | `-32000` (`InvalidTransaction`): `Transaction is missing or has invalid required signatures` |
| Missing `x-api-key` header with `[kora.auth]` enabled | `margin` | Refused | HTTP `401` (empty body) |
| Token-fee transaction without Kora fee-payment instruction | `margin` (`0.1`) | Refused | `-32000` (`InvalidTransaction`): `Insufficient token payment. Required 11055 lamports` |
| `estimateTransactionFee` + `getPaymentInstruction` + `signAndSendTransaction` (`15000000` payment) | `margin` (`0.1`) | Pass | `3E7j5s1RYU1riiJRfDPZwTRqVALfZnpP3SjKf1WyrNRG2GEdiTLNvD1oCJJ2Nytj2hF1mM9bHB6ibbMMWm6rZ7RF` (`feeLamports=11055`, `feeToken=11055`, Kora ATA `+11055`, merchant reached `50000000`, user stayed at `0` lamports) |

## Not verified

- Turnkey, Privy, Vault, and Openfort signer backends in `solana-keychain` were inspected in source (`crates/lib/src/signer/config.rs`) and not executed live against external signer APIs.
- Redis caching (`[kora.cache]`), Redis usage limits (`[kora.usage_limit]`), and Jito bundle submission (`[kora.bundle]`) were disabled and not exercised.
- Jupiter live token oracle (`price_source = "Jupiter"`) was not exercised; `margin` mode used `price_source = "Mock"`.
- No transactions were submitted to public Solana devnet; all execution checks ran against a local Surfpool fork of devnet.

## Integration and architecture findings

1. **Workspace isolation via JSON-RPC sidecar:** `kora-lib` `3.0.0` pins `solana-sdk = "4.1.0"`, `solana-client = "4.3.2"`, and `rust-toolchain.toml` (`nightly-2026-07-13`; `Dockerfile` uses `rust:1.97`). TSIX's Rust workspace pins `rust = "1.89.0"` and Solana v3 crates, while `payments-core` is Go. Running `kora` as a standalone sidecar RPC container completely avoids Rust and Go dependency conflicts, while `@solana/kora@0.3.0` (`@solana/kit@^8.5.0`) works directly alongside TSIX's `@solana/kit@8.6.0`.
2. **Persistence-before-broadcast (`ADR 0021`):** `payments-core` and `agent-control` must persist a transaction signature before broadcasting and never discard an unresolved send. `kora`'s `signTransaction` returns `{ signed_transaction, signer_pubkey, lighthouse_assertion_added }` without broadcasting, so callers can persist the signed wire bytes and signature in Postgres before submitting to RPC. By contrast, `signAndSendTransaction` with `respond_after = "signed"` spawns a background broadcast and returns before send is attempted, carrying no delivery guarantee.
3. **`sig_verify` vs Kora fee-payer simulation:** Passing `sig_verify: true` in `signAndSendTransaction` runs `simulateTransaction` with `sig_verify = true` before Kora signs the transaction, failing with `Transaction did not pass signature verification` because the fee-payer signature slot is still empty. Keeping `sig_verify = false` (Kora's default) still enforces `require_verified_signatures_except(&fee_payer)` inside `signAndSendTransaction`.
4. **`[kora.lighthouse]` vs pre-signed client transactions:** Enabling `[kora.lighthouse]` appends a balance assertion inside `signTransaction`, which mutates the transaction message and invalidates any existing user/agent signatures. Lighthouse cannot be enabled when clients sign before Kora.
5. **Compatibility with `agent-control` (`AC-05`) and `@solana/kora` `getPaymentInstruction`:**
   - `services/agent-control/src/inspection/mod.rs` currently checks `message.account_keys.first() == Some(&intent.payer)` (`FeePayerMismatch`) and rejects multiple token transfers (`MultipleTransfers`) or unchecked `Transfer` (`UncheckedTransfer`). Before `agent-control` (`AC-07`) routes agent executions through Kora, `AC-05` must be updated to allow a configured external Kora fee-payer pubkey.
   - `@solana/kora@0.3.0`'s `getPaymentInstruction` emits a classic SPL unchecked `Transfer` (`getTransferInstruction` from `@solana-program/token`), not `TransferChecked` and not Token-2022. If TSIX later enables token-reimbursed fee modes (`margin` or `fixed`) or Token-2022 fee tokens, callers should build a `TransferChecked` fee instruction directly using `estimateTransactionFee` rather than `getPaymentInstruction`.
6. **API-key auth error shape:** Kora's `ApiKeyAuthLayer` rejects unauthenticated requests with HTTP `401` and an empty response body, which causes `KoraClient` in `@solana/kora@0.3.0` to throw a JSON parse `SyntaxError` rather than a `KoraError`. Service wrappers should check HTTP status before decoding JSON.
