# RS-01 Swig selection gate

- Issue [#33](https://github.com/dakewamama/TSIX/issues/33)
- Proposed decision [ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)
- Recorded 2026-12-07

## Provenance

| Component | Version | Pinned source | License |
|---|---|---|---|
| Swig Solana program (`swig`) | `3.0.0` | [`anagrambuild/swig-wallet@c6412783`](https://github.com/anagrambuild/swig-wallet/tree/c64127837995818ef5d1e161bbc367391a1b5765) | AGPL-3.0 |
| Swig Rust SDK (`swig-sdk`) | `3.0.0` | [`anagrambuild/swig-protocol-sdk@6e21dfda`](https://github.com/anagrambuild/swig-protocol-sdk/tree/6e21dfdababba54082810f3f79f84e98e01e1e07) | AGPL-3.0 |
| Swig TypeScript SDK (`@swig-wallet/kit`) | `3.0.0` | [`anagrambuild/swig-protocol-sdk@6e21dfda`](https://github.com/anagrambuild/swig-protocol-sdk/tree/6e21dfdababba54082810f3f79f84e98e01e1e07) | Apache-2.0 |
| Swig TS source repo (`swig-ts`) | `0.2.0-beta.2` (`kit 2.1.0`) | [`anagrambuild/swig-ts@5ca55572`](https://github.com/anagrambuild/swig-ts/tree/5ca5557244c858245f247b49ffe4a0a9b3a0943d) | Apache-2.0 |

Audits shipped in `anagrambuild/swig-wallet/audits/`: Accretion (`2025-accretion-anagram-swig-audit-A25ANA2.pdf`) and Halborn executive summary (`2026-halborn-swig-wallet-assessment-executive-summary.pdf`, August 2026).

Deployed devnet program inspected on 2026-12-07 (`solana program show`):

| Field | Value |
|---|---|
| Program ID | `swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB` |
| ProgramData | `Bb6gN8CtkMXf7cfXKnWysmdBg5B8EZfP5kus5TsyH5Es` |
| Upgrade authority | `yRtJa2jbNRv5KR7qKTi4ZFQ1GGjbkyPHra5C7G4NtPb` |
| Last deployed slot | `530286486` |
| Binary SHA-256 (`swig-devnet.so`) | `6f0df149009a05d9bab25e5604e97d664a4844ba8a175681f6aaef33c99cdb8e` |
| ELF flags | `0x3` (SBPF v3; requires Agave 4.x or Surfpool, fails on Agave 3.1.14 `solana-test-validator`) |

## Reproduce

Install the pinned TypeScript packages into a temporary directory outside the repository so TSIX lockfiles stay clean, then run [rs-01-swig.mjs](rs-01-swig.mjs) against Surfpool forked from devnet (`surfpool 1.5.0`) or directly against devnet with a funded payer keypair:

```sh
mkdir -p /tmp/swig-rs01-devnet
printf '{"name":"swig-rs01-spike","private":true,"type":"module"}\n' > /tmp/swig-rs01-devnet/package.json
pnpm --dir /tmp/swig-rs01-devnet add @swig-wallet/kit@3.0.0 @solana/kit@2.3.0 @solana-program/token@0.5.1 @solana-program/system@0.7.0
node docs/research/rs-01-swig.mjs --sdk-dir /tmp/swig-rs01-devnet --url surfpool
```

To run directly against Solana devnet (when faucet airdrops are available or with a pre-funded keypair):

```sh
node docs/research/rs-01-swig.mjs --sdk-dir /tmp/swig-rs01-devnet --url devnet --payer /path/to/payer.json
```

Note on `@swig-wallet/kit@3.0.0` dependency range: its `package.json` declares `"@solana/kit": "^2.1.0"`, but importing `@swig-wallet/kit` against exact `@solana/kit@2.1.0` fails at runtime with `SyntaxError: The requested module '@solana/kit' does not provide an export named 'isFullySignedTransaction'`. Installing `@solana/kit@2.3.0` (matching upstream `bun.lock`) resolves the import.

## Observed test evidence

The refusal rows record the original preflight observations. The original harness could count an unexpected outcome as a refusal. The updated harness requires matching simulation errors and Swig program logs. See [RS-09](rs-09-delegated-payment.md) for independent checks of the finalized payment and revocation.

Executed via `node docs/research/rs-01-swig.mjs --sdk-dir /tmp/swig-rs01-devnet --url devnet --payer /tmp/swig-rs01-devnet/funder.json` on Solana devnet (`https://api.devnet.solana.com`) against `swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`:

- Swig account: [`2R9dXnRnnmhv56EFQoQ2W8tT7TD3NbatexdKsVePeqfM`](https://explorer.solana.com/address/2R9dXnRnnmhv56EFQoQ2W8tT7TD3NbatexdKsVePeqfM?cluster=devnet)
- Swig wallet address: [`61XWFyNjK2vYPMh9TkJd5zU6r9nnSiAEXMK4nWPfR77f`](https://explorer.solana.com/address/61XWFyNjK2vYPMh9TkJd5zU6r9nnSiAEXMK4nWPfR77f?cluster=devnet)
- Test mint (6 decimals): [`4Nn6vG4AnEYX58afuGxJ5MDvfqUikArj9twUb4TfeaGy`](https://explorer.solana.com/address/4Nn6vG4AnEYX58afuGxJ5MDvfqUikArj9twUb4TfeaGy?cluster=devnet)
- Swig token account (ATA): [`62epU5rYcnD2jBUgx4w9iq7WHv27epH2U8aM9YTsnkdP`](https://explorer.solana.com/address/62epU5rYcnD2jBUgx4w9iq7WHv27epH2U8aM9YTsnkdP?cluster=devnet)

| Check | Outcome | Observed signature or refusal |
|---|---|---|
| Create Swig wallet (`All` root role `0`) | Pass | [`atyZQu6Qr...obzUPS23`](https://explorer.solana.com/tx/atyZQu6QrGq7bJHezXPz2JL4vvcLR9oJHNXzmFZKTXCESstFtzaTSUH3vrgTFaMqNbo3fmmtcF6XvScobzUPS23?cluster=devnet) |
| Add role `1` (`TokenLimit` 100M + `Program` SPL Token) | Pass | [`SnXo7gffT...yZ3dQBQ4a`](https://explorer.solana.com/tx/SnXo7gffTDvXKa1MJLc5AxKs9W5xvytVL4TGYj5bAtS73dNzU7FvCParG5nbEkhLvgTXVgD9GqMEGzyZ3dQBQ4a?cluster=devnet) |
| Spend `40000000` within `TokenLimit` | Pass | [`3kaoqxvDF...WaZGSVAHdR`](https://explorer.solana.com/tx/3kaoqxvDFH1CiDS8AwgJRrhvkLrt574i6LJ4xwCWR1qz9wzboR8hD1trbra9xmXsNGvnmdb3N8dRxQWaZGSVAHdR?cluster=devnet) |
| Spend `70000000` over remaining `60000000` | Refused | `custom program error: 0xbc3` (`3011`, `PermissionDeniedInsufficientBalance`) |
| Unallowlisted `SystemProgram` transfer by role `1` | Refused | `custom program error: 0xbbe` (`3006`, `PermissionDeniedMissingPermission`) |
| Role `2` `TokenRecurringLimit` (`50000000` / `8` slots): spend `40000000` | Pass | [`oZe4DRU27...oqqKEyRqFx`](https://explorer.solana.com/tx/oZe4DRU27VSeHDj5BMLbcLjBHxaY6C2Z9X7LRSvRiUTWdn7FKDTzW4p2gKAjqVRGwg1VuPJ4DZKVmoqqKEyRqFx?cluster=devnet) |
| Role `2` second spend `20000000` in same slot window | Refused | `insufficient funds for instruction` (`ProgramError::InsufficientFunds`) |
| Role `2` spend `40000000` after advancing > 8 slots | Pass | [`Bu5sj4nVN...qBtmjjzNqMZ`](https://explorer.solana.com/tx/Bu5sj4nVNM45rc2japQGxBwDcc5RxwZQGbCnVXSwSwb75uaLNYJ9YS5SqGfUCdSyRpwRZkQsUmahqBtmjjzNqMZ?cluster=devnet) |
| Role `3` `TokenDestinationLimit` (`100000000` to `merchantAAta`): allowed ATA | Pass | [`2BBZkp1De...iFddw5PFPFy`](https://explorer.solana.com/tx/2BBZkp1DerqofYqocV7jzmY87GwdLJpE48ws9u8qVVVEs1JgtVPzYJQRN1svLHPjWPfvhDtbwYfFDiFddw5PFPFy?cluster=devnet) |
| Role `3` transfer to `merchantBAta` | Refused | `custom program error: 0xbbe` (`3006`, `PermissionDeniedMissingPermission`) |
| Role `4` `Ed25519Session` (`8`-slot session key execution) | Pass | [`DgBaLs3cP...skNt4iWMEN`](https://explorer.solana.com/tx/DgBaLs3cPuQ84BPg3iJv8FJVPLyYDT9fWG244L23yG98qw8VTmFrWE1SAPFdCEGxSknr7m9voG9jCskNt4iWMEN?cluster=devnet) |
| Role `4` execution after session expiry (> 8 slots) | Refused | `custom program error: 0xbc6` (`3014`, `PermissionDeniedSessionExpired`) |
| `AddAuthorizationLockV1` probe without `ManageAuthorizationLocks` | Refused | `custom program error: 0xbbe` (`3006`, `PermissionDeniedMissingPermission`, confirms instruction is live on devnet) |
| Root revokes role `1` (`RemoveAuthorityV1`) | Pass | [`4xePGmqmG...voNWu7jCUWD`](https://explorer.solana.com/tx/4xePGmqmGUbtRgFgH5swWQxHQnkQmKv3iihQd52JpqNbLSsEoWaV9E6aMCWnFWRAW43CMHW6S3p3jvoNWu7jCUWD?cluster=devnet) |
| Revoked role `1` attempts transfer on next transaction | Refused | `custom program error: 0xc` (`12`, `InvalidAuthorityNotFoundByRoleId`) |

## Semantic comparison against TSIX requirements

| Requirement | Swig behavior observed | Fit and gaps |
|---|---|---|
| Roles and separation of signers | Root (`All`) and independent Ed25519 / session / secp256k1 / secp256r1 / `ProgramExec` roles | Strong fit. Root cannot be removed (`PermissionDeniedCannotRemoveRootAuthority`). |
| Token spending limits | `TokenLimit` enforces a mutable remaining balance per mint | Partial fit. No separate per-tx cap (must pair or rely on recurring limit) and no cross-mint USD normalization. |
| Recurring windows | `TokenRecurringLimit` resets on aligned slot boundaries `(current_slot / window) * window` | Partial fit. Measured in slots rather than Unix time; one window per `(role, mint)` rather than simultaneous 24h rolling ring, 30d window, and lifetime cap. |
| Destination restrictions | `TokenDestinationLimit` and `TokenRecurringDestinationLimit` | Partial fit. Keyed by `(mint, destination_token_account)`, not merchant owner pubkey. |
| Program allowlists | `Program` and `ProgramCurated` checked whenever `instruction.uses_swig_signer` is true | Good fit for CPI allowlisting. Does not pin Token-2022 transfer-hook programs globally, though `sign_v2` accounts debits via balance deltas across SPL Token and Token-2022. |
| Delegated execution | `Ed25519Session` activates a temporary session key with slot expiry; `SubAccountV2` isolates balances per sub-account | Gap for `AC-09`. Roles are flat: Swig has no parent-child role delegation where a sub-agent's spend charges an ancestor's allowance. |
| Revocation | `RemoveAuthorityV1` removes a role immediately (blocked only if the role holds active authorization locks) | Strong fit for immediate revocation; lock blocking aligns with `RS-10` commitment semantics. |
| Events and approvals | Pinocchio program without Anchor `emit_cpi!`; no `PendingApproval` payload-hash PDA | Gap for `IX-01` and `AC-08`. Indexer must decode Swig instructions and token deltas; approvals must use owner co-signing, Swig multisig, or `ProgramExec` rather than a custom approval PDA. |

## Integration and license findings

1. **License split:** `swig` and `swig-sdk` (`3.0.0`) are **AGPL-3.0**, whereas `@swig-wallet/kit` and `@swig-wallet/lib` (`3.0.0`) are **Apache-2.0**. Linking `swig-sdk` directly inside `services/agent-control` would introduce AGPL-3.0 obligations and pull `solana-sdk 4.0.1` into a Rust `1.89` / `solana-v3` workspace.
2. **TS SDK version conflict:** `@swig-wallet/kit@3.0.0` depends on `@solana/kit@^2.1.0` (requiring `2.3.0`), whereas TSIX pins `@solana/kit@8.6.0`.
3. **Lightweight adapter option:** Swig instructions (`CreateV1`, `AddAuthorityV1`, `RemoveAuthorityV1`, `CreateSessionV1`, `SignV2`) are compact fixed-header binary layouts targeting `swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`. `agent-control` can encode those instructions directly via an internal adapter without taking an AGPL-3.0 crate dependency or upgrading the workspace to Solana v4 crates.
4. **Implication for `RS-10` and `AC-03`:** `AddAuthorizationLockV1` is present in the deployed devnet bytecode (though not yet published in `swig-sdk 3.0.0` on crates.io). `RS-10` (Experiment 3) must verify whether Swig authorization locks can enforce shared budget exposure across a direct payment and a metered session before any decision to build `tsix_agent_vault`.
