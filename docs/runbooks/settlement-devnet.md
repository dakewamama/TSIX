# Settlement program devnet deploy

Owner: whoever holds the deploy wallet. Agents must not run this; the `deploy-guard` hook blocks it.

`mise run deploy:settlement` (`tools/scripts/settlement-devnet.mjs`) deploys `programs/tsix_payments` ([ADR 0040](../adr/0040-direct-payment-intent-rail.md)), creates the fee treasury token account and calls `initialize_config`. It records the result in `deploy/devnet/settlement.json`. The same safety notes as the [capstone runbook](capstone-devnet.md) apply: run it in WSL Ubuntu, and keep the signer out of agent reach.

## What it does

1. Refuses any cluster that is not devnet or localhost, validates `--fee-bps` (integer 0 to 9999) and the addresses, and refuses signer URIs such as `usb://ledger` and `prompt://` as `--wallet`. Before anything is sent it checks the RPC's genesis hash: devnet must report `EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`, localnet must be a URL whose host is exactly `127.0.0.1`, `localhost` or `[::1]`, and mainnet-beta is always refused. Then it asks you to type the cluster name.
2. Creates the program keypair `.keys/tsix_payments-program.json` with `solana-keygen new --no-bip39-passphrase --silent` if it does not exist, so no seed phrase is printed. That key is the program ID. Back it up privately; losing it means a new program ID. If `deploy/<cluster>/settlement.json` names another program ID, the run stops here, before any file edit or build.
3. Writes the program ID into `declare_id!` in `programs/tsix_payments/src/lib.rs` and into `[programs.devnet]` and `[programs.localnet]` in `Anchor.toml`, as `anchor keys sync -p tsix_payments` would.
4. Builds with `cargo build-sbf --tools-version v1.56 --arch v3` (skip with `--skip-build`) and hashes `target/deploy/tsix_payments.so`.
5. Reads chain state and prints a plan. Each step runs only when the chain needs it:
   - **deploy**: skipped when the program data on chain is the local `.so` byte for byte (plus zero padding) and the wallet is the upgrade authority. A different build is an upgrade. An immutable program or another upgrade authority stops the run.
   - **treasury**: the associated token account of `--treasury-owner` (default: the wallet) for the mint. Skipped when it exists with that mint and owner.
   - **initialize**: `initialize_config(fee_bps)` signed by the upgrade authority. Skipped when the config PDA holds the same mint, treasury, treasury owner and fee. Different values stop the run, because the program has no instruction to change the config.
6. Writes `deploy/devnet/settlement.json`. Signatures and timestamps of skipped steps carry over from the previous record. When the config exists but the record has no `initSignature` (an earlier run was unresolved and the transaction landed later), the script looks up the oldest successful `initialize_config` transaction on the config address and records it with its block time. If it cannot find one, it records `"unknown (landed after unresolved run)"` instead of guessing.

The mint defaults to the capstone test mint in `deploy/devnet/capstone.json`. The program accepts classic SPL Token mints only, so the Token-2022 USDG mirror is refused.

## Prerequisites

- WSL Ubuntu with the Agave 4.5.0-rc.1 CLI first on `PATH` and Agave 3.1.14 after it: `export PATH="$HOME/.local/share/solana/install/releases/4.5.0-rc.1/solana-release/bin:$HOME/.local/share/solana/install/releases/3.1.14/solana-release/bin:$PATH"`. Devnet accepts only SBPF V3 deploys ([ADR 0051](../adr/0051-sbpf-v3-for-devnet-deploys.md)) and the 3.1.14 CLI cannot parse a V3 ELF; the 4.5 release has no `cargo-build-sbf`, so the build still comes from 3.1.14. Anchor is not needed.
- `pnpm install` done (the script uses `@solana/kit` from `apps/capstone-cli` to send `initialize_config`).
- A devnet keypair file as the wallet, by default `~/.config/solana/id.json`. `initialize_config` must be signed by the upgrade authority in the script's process, so the script refuses `usb://ledger`, `prompt://` and other signer URIs at the start, before it spends any SOL.
- About 4.5 SOL for a first deploy (program data rent plus a temporary buffer of the same size, about 2.25 SOL each for a 320 KB build). The buffer rent comes back after the deploy. The script computes the exact amount from rent and stops before deploying if the wallet has less.

## Run

```bash
solana airdrop 2 --url devnet         # or fund at https://faucet.solana.com, repeat until about 5 SOL
solana balance --url devnet
mise run deploy:settlement -- --fee-bps 25
```

Optional flags: `--mint <address>`, `--treasury-owner <address>`, `--wallet <keypair.json>`, `--skip-build`. Rehearse on a local validator first with `solana-test-validator` running and `node tools/scripts/settlement-devnet.mjs --url localnet --fee-bps 25`; it airdrops SOL and writes `deploy/localnet/settlement.json`.

## Verify

```bash
solana program show <programId> --url devnet       # Authority is your wallet, Data Length matches the .so
spl-token account-info --address <treasury> --url devnet
mise run deploy:settlement -- --fee-bps 25         # rerun: every step prints "skip"
```

The rerun is the check that the record and the chain agree: it rebuilds, compares the program data hash, the treasury and the config, and changes nothing.

## After a run

Commit `deploy/devnet/settlement.json`, `programs/tsix_payments/src/lib.rs` and `Anchor.toml`. Never commit `.keys/`. Then run `mise run build:settlement` and `mise run test:settlement` so the IDL and the LiteSVM tests use the new program ID.

## What consumes the record

Payments Core has no settlement program setting yet. The rail work that remains for #53 (listed in the #148 PR body) builds the `pay_intent` transaction and verifies the program ID, the canonical intent PDA, the terms and finality before it confirms a payment (ADR 0040). That work reads from `deploy/devnet/settlement.json`:

- `programId`: the program Payments Core must see invoked, and the PDA program for `["intent", merchant, intent_id]`.
- `configAddress`, `mint`, `treasury`, `treasuryOwner`, `feeBps`: the terms every intent inherits; the expected fee is `gross * feeBps / 10000` rounded down in base units.

It also needs a generated client. `clients/` has no `tsix_payments` client yet; adding one means a `programs` entry in `tools/scripts/gen.mjs`, an Anchor 1.2.2 build for the IDL with the deployed program ID, and `mise run gen`.

## Failure handling

- `deploying needs about N SOL`: fund the wallet and rerun.
- Deploy interrupted: rerun. The upload resumes into `.keys/devnet/tsix_payments-deploy-buffer-keypair.json`.
- `the record names program X but the program keypair is Y`: the program keypair changed. Restore it; do not delete the record to get past this.
- `config is already initialized with other values`: the config cannot change. Rerun with the recorded values, or deploy a new program ID.
- `--wallet ... is a signer URI`: pass a keypair file for the upgrade authority.
- `... has genesis X, not devnet` or `is not a local validator`: the `--url` does not point at the cluster it claims. Fix the URL.
- `initialize_config ... is unresolved` (exit code 2): the transaction was signed and may still land. This includes RPC or network errors during the send or the status polling. It is not a failure. Look up the printed signature on the explorer, then rerun; the rerun skips the step if the config exists and recovers the signature into the record.
