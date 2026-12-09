# PP-04 USDT and USDG mint verification

- Issue [#67](https://github.com/dakewamama/TSIX/issues/67)
- Verified 2026-12-09 against Solana mainnet (read only) and a local validator
- Record updated by the [mirror mint script](../../tools/scripts/mirror-mints.mjs)

## Provenance

| Mint | Program | Decimals | Authorities at read time |
|---|---|---|---|
| USDT `Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB` | `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA` | 6 | Mint and freeze `Q6XprfkF8RQQKoQVG33xT88H7wi8Uk1B1CC7YAs69Gi` |
| USDG `2u1tszSeqZ3qBWF3uNGPFc8TzMk2tdiwknnRMWGWjGWH` | `TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb` | 6 | Mint `8kC6WyMQvcKynL3oXxJdH1aH6sEpuL4KQHX2tY8nDkwy`, freeze and extension authority `2apBGMsS6ti9RyF5TwQTDswXBWskiJP2LD4cUEDqYJjk` |

USDT is a classic SPL Token mint with no extensions. USDG is a Token-2022 mint. Accounts were read with `getAccountInfo` and `spl-token display` at finalized commitment. The captured `spl-token display` output is stored in [`tools/scripts/test/fixtures/usdg-mainnet.json`](../../tools/scripts/test/fixtures/usdg-mainnet.json) and [`usdt-mainnet.json`](../../tools/scripts/test/fixtures/usdt-mainnet.json).

## USDG Token-2022 extensions

| Extension | Observed state | Mirror behavior |
|---|---|---|
| `mintCloseAuthority` | Set to the extension authority | Set to the mirror mint authority |
| `permanentDelegate` | Set to the extension authority | Set to the mirror mint authority |
| `transferFeeConfig` | 0 basis points, 0 maximum fee, older and newer | 0 basis points, 0 maximum fee |
| `confidentialTransferMint` | `autoApproveNewAccounts: false` | Manual approval |
| `confidentialTransferFeeConfig` | `harvestToMintEnabled: true` | Enabled by the confidential transfer flag |
| `transferHook` | Authority set, **`programId: null`** | Extension present, no program id |
| `metadataPointer` | Points to the mint itself | Points to the mirror mint |
| `tokenMetadata` | `Global Dollar`, `USDG`, `https://token-metadata.paxos.com/usdg_metadata/prod/solana/usdg_metadata.json` | Same name, symbol and URI |

The transfer hook program id is null. The extension exists so the authority can install a hook later, but there is no hook program to mirror today. USDG also charges no transfer fee. The extensions that change transfer behavior now are the permanent delegate and confidential transfers.

## Mirror mints

`tools/scripts/mirror-mints.mjs` creates one mirror per real mint. It never copies the real authorities, because those keys are not available on devnet. The mirror mint authority, freeze authority and extension authorities are the local wallet that runs the script; the token metadata update authority defaults to the mint keypair.

| Mirror | Program | Creation |
|---|---|---|
| USDT | Classic SPL Token | `spl-token create-token --decimals 6 --enable-freeze` |
| USDG | Token-2022 | `spl-token create-token --program-2022 --decimals 6 --enable-freeze --enable-close --enable-permanent-delegate --enable-confidential-transfers manual --enable-metadata --enable-transfer-hook --transfer-fee-basis-points 0 --transfer-fee-maximum-fee 0`, then `spl-token initialize-metadata` with the real name, symbol and URI |

The script compares the created mint against the built-in PP-04 spec and, unless `--skip-source` is set, against the real source mint read from `--source-rpc`. The comparison ignores authority addresses and fee epochs, which are expected to differ, and checks the program, decimals, authority presence, extension set, fee basis points, hook program id, metadata and confidential approval mode.

## Reproduce

Unit tests use the captured real and mirror account JSON:

```sh
mise run test:scripts
```

The integration check clones the real mints from mainnet into a throwaway local validator, creates the mirrors on that validator, compares the shapes and moves 25 base units of the mirrored USDG:

```sh
mise run test:mirrors
```

Mainnet is read only in this check: `solana-test-validator --clone` copies the two mint accounts into a local ledger, and every transaction runs on that local validator. The validator and the generated keys are removed when the check ends.

Recorded run on 2026-12-09:

```text
PASS usdt_cloned_mint_matches_mirror
PASS usdg_cloned_mint_matches_mirror
PASS usdg_mirror_transfer: 25 base units received
```

The mint addresses printed by that run are local to the throwaway ledger and do not exist on devnet.

## Devnet provisioning

A human with a funded devnet wallet runs:

```sh
mise run deploy:mirrors
```

The script refuses mainnet, requires an interactive terminal for devnet, creates the mints only when they do not exist, and writes `deploy/devnet/mirror-mints.json`. Commit that record. Never commit `.keys/`.

Provisioned on 2026-12-09 from wallet `8jKT7SNagJ84SbMA9e2VFzruG6kw6EXTh58HZomhzWRf`. The record is [`deploy/devnet/mirror-mints.json`](../../deploy/devnet/mirror-mints.json).

| Mirror | Devnet address | Program | Decimals |
|---|---|---|---|
| USDT | `9hCaN7b1U6DzVosLFVd94PxDyyDGRRs3ZEHcZq4jamZK` | Classic SPL Token | 6 |
| USDG | `CJ8iji2oDGxKyGEtC6i4J3zDXVKQGidPJQQ1KwDowXX9` | Token-2022 | 6 |

Both mints were read back from devnet after creation and match the expected program, decimals, freeze authority presence and extension set. The mint authority and freeze authority are the provisioning wallet, not the Paxos or Tether authorities.

## Not verified

- No transaction was sent to mainnet.
- The real USDG mint and its permanent delegate were not exercised, because the Paxos authorities are not available.
- Confidential transfers were not executed. The mirror carries the same mint extensions, but account-level confidential transfer state is out of scope for PP-04.
- The USDG transfer hook has no program id, so a hook program is not mirrored.
