# Capstone devnet provisioning and deploy

Owner: whoever holds the deploy wallet. Agents must not run this; `.claude/settings.json` denies it.

The `tsix_payments` settlement program has its own script and runbook: [settlement-devnet.md](settlement-devnet.md).

## What it does

`mise run deploy:devnet` (`tools/scripts/devnet.mjs`) runs these steps. Each one checks chain state first, so a rerun only does what is missing.

1. Refuses any cluster that is not devnet or localhost, and refuses to run without an interactive terminal. You type the cluster name to confirm; there is no flag to skip this.
2. Checks the wallet has about 3 SOL for the program deploy.
3. Creates the test mint, agent and merchant keypairs in `.keys/devnet/` (gitignored) if they do not exist.
4. Creates the test mint (6 decimals, mint authority is the wallet).
5. Creates the owner's source and the merchant's destination associated token accounts.
6. Mints up to 100 whole tokens into the source.
7. Writes the mint to `programs/tsix_agent_payments/test-mint.toml` (spec REQ-11, fixed build-time mint).
8. Builds with `TSIX_TEST_MINT` set and deploys (or upgrades) program `8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN` with the wallet as upgrade authority.
9. Writes `deploy/devnet/capstone.json` and renders `docs/capstone/devnet.md`.

The owner in the capstone flow is the deploy wallet. The script passes key file paths to the Agave CLIs and never opens them.

## Keep the signer out of agent reach

The terminal confirmation, the `deploy-guard` hook and the permission deny rules stop an agent from running this by accident. They do not stop a process that runs as your OS user from reading a plaintext keypair file and signing with it. The real boundary is the signer:

- Recommended: a Ledger (`--wallet usb://ledger`) or a seed-phrase prompt (`--wallet prompt://`). Every signature then needs you.
- If you use a keypair file, keep it outside the repo, and do not leave an agent session running with shell access while the file holds devnet SOL you care about.

`--smoke` needs a keypair file for the owner; with a Ledger, run `apps/capstone-cli` by hand after provisioning.

## Where to run it

Run it in WSL Ubuntu, not PowerShell or the Windows terminal: on Windows `anchor build` fails on its Agave self-install and `solana-test-validator` needs symlink rights. In WSL, install the pinned Agave with `agave-install init 3.1.14` and run from `/mnt/d/Web3/Turbin3/Capstone/TSIX` (or a clone inside the WSL filesystem, which builds faster).

A Ledger is not visible inside WSL unless it is attached with `usbipd-win`, and `usb://ledger` fails with `no device found` when no unlocked Ledger with the Solana app open is attached. Without a Ledger, use `--wallet prompt://` (enter the seed phrase at signing time; nothing is written to disk) or a keypair file inside WSL.

## Prerequisites

- Agave 3.1.14 CLI on PATH (`solana`, `solana-keygen`, `spl-token`) and Anchor 1.2.2.
- `target/deploy/tsix_agent_payments-keypair.json`, the program ID keypair (ADR 0009). Without it the program ID changes; restore it before deploying.
- A devnet wallet at `~/.config/solana/id.json` or passed with `--wallet`, funded at <https://faucet.solana.com>.
- `pnpm install` done, for `--smoke`.

## Rehearse first (no wallet)

`mise run e2e:localnet` runs the program and `apps/capstone-cli` against a throwaway validator with generated keys: register, pay, then one refused attempt for each CLI-reachable refusal (REQ-03, REQ-07 to REQ-15). Build the program first (`mise run build:program`); the task only builds the clients. `solana-test-validator` needs symlink rights, so on Windows run it inside WSL with the Linux Agave CLI.

## Devnet test suite

`mise run test:devnet` runs the same checks against the deployed devnet program and the provisioned test mint, signs with `~/.config/solana/id.json` (or `--wallet`), and writes `docs/capstone/devnet-tests.md`. It needs a few thousand lamports of fees. It registers one fresh agent, creates one token account owned by an unregistered wallet for the wrong-owner refusals, and leaves them on devnet. It refuses mainnet and a wallet that does not match `deploy/devnet/capstone.json`, so the teammate who holds the deploy owner keypair must run it if that key is not on your machine.

The LiteSVM suite stays the complete requirement suite: REQ-01, REQ-05 and REQ-06 are missing-signature checks that a signed devnet transaction cannot express.

## Run

```powershell
mise run deploy:devnet                                    # provision, build, deploy, record
node tools/scripts/devnet.mjs --url devnet --smoke        # also register the agent and pay 1 token
node tools/scripts/devnet.mjs --url devnet --skip-deploy  # provision and record only
```

Localnet: start `solana-test-validator` and run `mise run deploy:localnet`. It airdrops SOL and records to `deploy/localnet/capstone.json` without touching the docs.

## After a run

Commit `programs/tsix_agent_payments/test-mint.toml`, `deploy/devnet/capstone.json`, `docs/capstone/devnet.md` and `docs/capstone/devnet-tests.md`. Never commit `.keys/`. Back up `.keys/devnet/` and the program keypair somewhere private; the mint keypair is not needed again once the mint exists, but the agent keypair signs every payment.

## Failure handling

- `deploying needs about 3 SOL`: fund the wallet and rerun.
- Deploy interrupted (`Blockhash expired`, `Max retries exceeded`): rerun. Earlier steps are skipped, and the upload resumes into the same buffer (`.keys/devnet/deploy-buffer-keypair.json`). Buffers left by runs before that existed hold rent; recover it with `solana program close --buffers --url devnet --keypair <wallet>`.
- Program ID mismatch: the local program keypair is not the one in `Anchor.toml`. Restore the right file; do not change the declared ID.
- `--smoke` payment failed after sending: check the printed signature on the explorer before rerunning. A rerun uses a new payment ID.
