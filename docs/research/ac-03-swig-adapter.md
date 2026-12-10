# AC-03 Swig on-chain enforcement adapter

- Issue [#73](https://github.com/dakewamama/TSIX/issues/73)
- Decision [ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)
- Recorded 2026-12-09

## Summary

`agent-control` encodes Swig instructions directly in Rust and proves the two AC-03 outcomes against the deployed Swig program on a devnet fork:

- a payment that would exceed the agent's token limit is refused on-chain with custom error `3011`;
- after the agent role is removed, the next payment is refused on-chain with custom error `12`.

No AGPL crate is linked and the server binary gains no new dependency. The encoder is a pure module plus a test-only JSON bridge binary.

## Implementation

| Path | Purpose |
|---|---|
| `services/agent-control/src/swig/pubkey.rs` | Base58 `Pubkey` wrapper, no Solana SDK |
| `services/agent-control/src/swig/pda.rs` | `swig` and `swig-wallet-address` PDA derivation |
| `services/agent-control/src/swig/actions.rs` | `All`, `Program`, `TokenLimit`, `TokenRecurringLimit`, `TokenDestinationLimit` actions |
| `services/agent-control/src/swig/instruction.rs` | `CreateV1`, `AddAuthorityV1`, `RemoveAuthorityV1`, `CreateSessionV1`, `SignV2` |
| `services/agent-control/src/bin/swig-encode.rs` | Test-only JSON to base64 instruction bridge |
| `services/agent-control/tests/fixtures/swig/instructions.json` | Frozen reference instructions |
| `tools/scripts/ac03-swig-enforcement.mjs` | Surfpool proof of limit refusal and revocation |

The module is declared in `src/main.rs` but is not yet called by an endpoint. Endpoints adopt it with AC-08 and AC-09.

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
7. calls the Rust `remove_authority_v1` encoder to revoke the agent role;
8. simulates another payment and asserts the next-transaction refusal.

Recorded run on 2026-12-09 (`surfpool 1.5.0`):

```text
ENV swig=3BkMV5rcLWvz8h6pDQNc9iJNTGyNazbR1kaJzGYQqhwC wallet=DKzL56njvbVE4j3ugvRz9SZC3ge2nZToGuJ9taMqhNVP mint=Cg7Z9JnUuCQmPEYg88sss2mhspwkht2xmEgBWbBtwqP2 create=5rCP1s4m4JppxEBCZQRD8B9ezfKQV3PuwznJ97qTekR8QKMoEaAwRyRpZfYdttR8nEhzQJjNNKxQ7dejrC5ycAzg
PASS add_agent_authority role=1 sig=2e3j9iWgKjJQN5kM29SNVUt3wLqBiBCPfj5xxJFLM84UKWiRFehUSbPeeDLEpzDrrS1YbvGHMCU9u3CZZXGCEMtQ
PASS within_limit amount=40000000 sig=TyfmQc5dV33crgYDxAEM9k9MKS4uvF2NfjxZi6sPaEoar959RGMYvXbkqQD8ZFPxUTxVmBPp5AoZQRbaF647uoG
REFUSED [PASS] over_limit amount=70000000 error=3011
PASS revoke_agent role=1 sig=5eSHzTqqoXWMx1QWurS4FMVivZFsCeJ4Qj1gNZK1qWqDomow1XcJswMATcsrDDjcaZw4cjquWgKKY71KNWJDmujo
REFUSED [PASS] revoked_next_transaction amount=10000000 error=12
ALL CHECKS PASSED
```

The keys and signatures are ephemeral to the throwaway fork. Every instruction in the run was produced by the Rust adapter. The harness uses `@solana/kit 8.6.0` from `apps/capstone-cli` only to build and submit transactions, and hand-builds the SPL Token setup instructions so it needs no second program client.

## Tests and CI

The hermetic tests run in `mise run test:rust`:

- action encoding matches the reference bytes for `All`, `TokenLimit`, `TokenRecurringLimit` and `TokenDestinationLimit`;
- PDA derivation matches the reference `create_v1` account addresses;
- `SignV2` account compaction and bytes match the reference fixture;
- all seven reference fixtures match the Rust encoder byte for byte.

`mise run test:ac03` is separate from `mise run test` because it needs Surfpool and a devnet fork. Hosted CI for this repository is currently locked at the account level (GitHub billing), so the CI check cannot be shown green until the account owner clears the lock. The AC-03 acceptance box is therefore left open with that reason rather than checked.

## Limitations

- `agent-control` owns the adapter; there is no public endpoint yet. AC-08 and AC-09 wire approvals and delegated budgets to it.
- Only the instructions used by AC-03 are encoded. Authority updates, sub-accounts and authorization locks stay out until a later issue needs them.
- Swig enforces token limits per mint and destination; cross-mint USD normalization and rolling 24h/30d rings remain off-chain, per ADR 0015.
- The adapter does not sign. The owner or agent signs the outer transaction; `agent-control` encodes and submits through its execution path once that lands.
