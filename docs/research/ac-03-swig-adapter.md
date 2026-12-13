# AC-03 Swig on-chain enforcement adapter

- Issue [#73](https://github.com/dakewamama/TSIX/issues/73)
- Decision [ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)
- Recorded 2026-12-09

## Summary

`agent-control` encodes Swig instructions directly in Rust and proves the two AC-03 outcomes against the deployed Swig program on a devnet fork:

- a payment that would exceed the agent's token limit is refused on-chain with custom error `3011`;
- after the agent role is removed, the next payment is refused on-chain with custom error `12`;
- the agent cannot sidestep the token limit through other SPL Token instructions on Swig-owned accounts (`Approve`, `SetAuthority`, `CloseAccount`, a transfer of a second mint).

No AGPL crate is linked and the server binary gains no new dependency. The encoder is a pure module plus a development JSON bridge binary that the server binary does not include.

## Implementation

| Path | Purpose |
|---|---|
| `services/agent-control/src/swig/pubkey.rs` | Base58 `Pubkey` wrapper, no Solana SDK |
| `services/agent-control/src/swig/pda.rs` | `swig` and `swig-wallet-address` PDA derivation |
| `services/agent-control/src/swig/actions.rs` | `All`, `Program`, `TokenLimit`, `TokenRecurringLimit`, `TokenDestinationLimit` actions |
| `services/agent-control/src/swig/instruction.rs` | `CreateV1`, `AddAuthorityV1`, `RemoveAuthorityV1`, `CreateSessionV1`, `SignV2`; `decode_sign_v2`, the exact inverse of the `SignV2` encoder |
| `services/agent-control/src/bin/swig-encode.rs` | Development JSON to base64 instruction bridge, separate from the server binary |
| `services/agent-control/tests/fixtures/swig/instructions.json` | Frozen reference instructions |
| `tools/scripts/ac03-swig-enforcement.mjs` | Surfpool proof of limit refusal and revocation |

The transaction inspection endpoint (AC-05) uses `decode_sign_v2` and the PDA helpers to inspect a Swig-wrapped agent payment. The encoders are not yet called by an endpoint. Endpoints adopt them with AC-08 and AC-09.

The endpoint then simulates the unsigned `SignV2` with `sigVerify: false`. That is enough for Swig. At the pinned commit, `ed25519_authenticate` (`state/src/authority/ed25519.rs`) accepts an Ed25519 role when the account at the authority index has the role's key and `is_signer()` is set. It verifies no signature itself and reads neither the instructions sysvar nor the Ed25519 precompile. `is_signer()` comes from the message header, which simulation keeps. The runtime verifies the signature when the signed transaction is sent. This comes from reading the source. The Surfpool harness simulates signed transactions only.

## Provenance

| Component | Version | Pinned source | License |
|---|---|---|---|
| Swig Solana program (`swig`) | `3.0.0` | [`anagrambuild/swig-wallet@c6412783`](https://github.com/anagrambuild/swig-wallet/tree/c64127837995818ef5d1e161bbc367391a1b5765) | AGPL-3.0, not linked |
| Swig TypeScript SDK (`@swig-wallet/kit`, `@swig-wallet/coder`) | `3.0.0` | [`anagrambuild/swig-protocol-sdk@6e21dfda`](https://github.com/anagrambuild/swig-protocol-sdk/tree/6e21dfdababba54082810f3f79f84e98e01e1e07) | Apache-2.0, fixture generation only |

Deployed devnet program inspected by [RS-01](rs-01-swig.md):

| Field | Value |
|---|---|
| Program ID | `swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB` |
| Binary SHA-256 (`swig-devnet.so`) | `6f0df149009a05d9bab25e5604e97d664a4844ba8a175681f6aaef33c99cdb8e` |
| Network | devnet, forked locally by Surfpool `1.5.0` |

## Wire format provenance

The layouts match `@swig-wallet/coder 3.0.0` and `@swig-wallet/kit 3.0.0` (Apache-2.0), which encode for the deployed program `swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB` (`3.0.0`). The committed fixture was generated once from those packages against the devnet Swig account used by [RS-01](rs-01-swig.md):

| Field | Value |
|---|---|
| Swig account | `2R9dXnRnnmhv56EFQoQ2W8tT7TD3NbatexdKsVePeqfM` |
| Wallet address | `61XWFyNjK2vYPMh9TkJd5zU6r9nnSiAEXMK4nWPfR77f` |
| Cases | `create_v1`, three `add_authority_v1` variants, `remove_authority_v1`, `create_session_v1`, `sign_v2` |

`services/agent-control/src/bin/swig-encode.rs` has a parity test that reads the fixture and asserts every program id, account meta and byte of instruction data. `cargo test -p agent-control` runs it, so a layout drift fails a hermetic test.

To regenerate the fixture, install the reference packages in a temporary directory outside the repository, then encode the same inputs and copy the resulting JSON over `services/agent-control/tests/fixtures/swig/instructions.json`:

```sh
mkdir -p /tmp/swig-ac03-fixtures
printf '{"name":"swig-ac03-fixtures","private":true,"type":"module"}\n' > /tmp/swig-ac03-fixtures/package.json
pnpm --dir /tmp/swig-ac03-fixtures add @swig-wallet/kit@3.0.0 @solana/kit@2.3.0 @solana-program/token@0.5.1 @solana-program/system@0.7.0
```

The fixture file records the source packages and the devnet account it was generated from.

## On-chain proof

`tools/scripts/ac03-swig-enforcement.mjs` starts `surfpool start --network devnet` on a throwaway port, so it exercises the real devnet Swig bytecode (SBPF v3) without touching a deployed network. Surfpool is needed because `solana-test-validator` from Agave 3.1.14 cannot load SBPF v3.

Run it with:

```sh
mise run test:ac03
```

The harness:

1. forks devnet and waits for the Swig program account to be executable;
2. creates a mint and mints `500` tokens to the Swig wallet's associated token account;
3. calls the Rust `create_v1` encoder to create a wallet whose root role is the owner;
4. calls the Rust `add_authority_v1` encoder to grant the agent `TokenLimit 100` on that mint and a `Program` allowlist for the token program;
5. sends a `40` token payment through the Rust `sign_v2` encoder, then checks both token balances;
6. simulates a `70` token payment that would exceed the limit and asserts the Swig refusal;
7. simulates the token-limit bypass attempts below and asserts each Swig refusal, then checks that neither Swig token account balance moved;
8. calls the Rust `remove_authority_v1` encoder to revoke the agent role;
9. simulates another payment and asserts the next-transaction refusal.

### Token-limit bypass attempts

The agent role holds `Program(TokenProgram)`, so Swig forwards any SPL Token instruction the agent wraps in `SignV2`. The harness checks that this grant does not let the agent move value outside `TokenLimit`. Each attempt is simulated as the agent and must fail at the Swig instruction with the Swig program as the first failing program:

| Attempt | Inner SPL Token instruction | Result |
|---|---|---|
| `approve_delegate` | `Approve` the agent as delegate for the full balance of the Swig wallet's token account | Refused, `custom program error: 0x2b` (`43`) |
| `set_owner` | `SetAuthority` (`AccountOwner`) moving the Swig wallet's token account to the agent | Refused, `custom program error: 0x2b` (`43`) |
| `close_empty_account` | `CloseAccount` on an empty Swig-owned token account, rent to the agent | Refused, `custom program error: 0xbbe` (`3006`, `PermissionDeniedMissingPermission`) |
| `second_mint_transfer` | `TransferChecked` of `40` tokens of a second mint the role has no limit for | Refused, `custom program error: 0xbbe` (`3006`, `PermissionDeniedMissingPermission`) |

Swig refused every attempt, so the adapter keeps the `TokenLimit` plus `Program(TokenProgram)` grant unchanged. Error `43` is recorded by code only; this run did not map it to a Swig error name.

Recorded run on 2026-12-10 (`surfpool 1.6.1`, Agave `3.1.14`):

```text
ENV swig=9Si7SkQWCyRWegh8yhcaf14AUPZXyJX2ta5PJqtYbo9E wallet=AUgpuXghdnxoKLfdQ466zywnD6tyVBqaBzqn2wJZAkbg mint=3T35R7zS7QjbGq3L1es3WkbExhNf4H2MSuFUsivg6aNi create=3X5bfgBGqt3o1ZvuvhdvyZ458GsDV3EorREdnoBX5ng27xQ1av3s5KgKzXE2rUtLTbqC283Qmbh5PSCoQgLprgNK
PASS add_agent_authority role=1 sig=4W5iZgcjMSwJ2R9qfquuDLFmGomHAo3SFDng74AUFL1385yH7a4ABKJfuNa3qDngtGqXepXEgwoQK1uvFJFU6Qdg
PASS within_limit amount=40000000 sig=2fcGd6vQn6ZLULWwS2whrWobAfJZVWGd4KBuqtP2PBHLkoG1hUdFFshwWaePuJ4uCNPKLq6mzirCFdn89eZFZaKj
REFUSED [PASS] over_limit amount=70000000 error=3011
REFUSED [PASS] approve_delegate error=43
REFUSED [PASS] set_owner error=43
REFUSED [PASS] close_empty_account error=3006
REFUSED [PASS] second_mint_transfer error=3006
PASS revoke_agent role=1 sig=4AknNxwixwsXyYYm6fVncz1ssc5B8ER2si4SXbnewmdzSsbocTSdC5uwT2NhZwNF23ddbRahPeFL89Ce4ECrcVgS
REFUSED [PASS] revoked_next_transaction amount=10000000 error=12
ALL CHECKS PASSED
```

The keys and signatures are ephemeral to the throwaway fork. Every instruction in the run was produced by the Rust adapter. The harness uses `@solana/kit 8.6.0` from `apps/capstone-cli` only to build and submit transactions, and hand-builds the SPL Token setup instructions so it needs no second program client.

## Tests and CI

The hermetic tests run in `mise run test:rust`:

- action encoding matches the reference bytes for `All`, `TokenLimit`, `TokenRecurringLimit` and `TokenDestinationLimit`;
- PDA derivation matches the reference `create_v1` account addresses;
- `SignV2` account compaction and bytes match the reference fixture;
- all seven reference fixtures match the Rust encoder byte for byte;
- every narrowing field (action count and length, inner instruction count, account index, data and payload length) returns a typed `EncodeError` on overflow instead of truncating;
- `SignV2` never marks the Swig account or wallet PDA as an outer signer.

`mise run test:ac03` is separate from `mise run test` because it needs Surfpool and a devnet fork. The on-chain acceptance criteria are met by the run above. Hosted CI is pending: GitHub Actions for this repository is locked at the account level by a billing issue, so the CI check cannot run until the account owner clears the lock.

## Limitations

- `agent-control` owns the adapter. Only transaction inspection reads `SignV2` through it; AC-08 and AC-09 wire approvals and delegated budgets to it.
- Only the instructions used by AC-03 are encoded. Authority updates, sub-accounts and authorization locks stay out until a later issue needs them.
- Swig enforces token limits per mint and destination; cross-mint USD normalization and rolling 24h/30d rings remain off-chain, per ADR 0015.
- The adapter does not sign. The owner or agent signs the outer transaction; `agent-control` encodes and submits through its execution path once that lands.
