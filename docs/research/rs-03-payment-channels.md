# RS-03 Payment Channels v1 selection gate

- Issue [#35](https://github.com/dakewamama/TSIX/issues/35)
- Proposed decision [ADR 0047](../adr/0047-payment-channels-metered-sessions.md)
- Recorded 2026-12-09

## Provenance

| Component | Version | Pinned source | License |
|---|---|---|---|
| Payment Channels program (`payment_channels`) | `0.1.0` (`CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX`) | [`solana-foundation/payment-channels@ab36e9b4`](https://github.com/solana-foundation/payment-channels/tree/ab36e9b4d07b7ccdc49f93986fa774fe9e4c5eba) | MIT |
| Rust client (`payment_channels_client`) | `0.1.0` (`solana-* ^3`, `borsh 1.0`, host/CPI crate) | [`solana-foundation/payment-channels@ab36e9b4`](https://github.com/solana-foundation/payment-channels/tree/ab36e9b4d07b7ccdc49f93986fa774fe9e4c5eba) | MIT |
| TypeScript client (`@payment-channels/client`) | `0.1.0` (unpublished, targets `@solana/kit ^6.1.0`) | [`solana-foundation/payment-channels@ab36e9b4`](https://github.com/solana-foundation/payment-channels/tree/ab36e9b4d07b7ccdc49f93986fa774fe9e4c5eba) | MIT |

Audit shipped in `solana-foundation/payment-channels/audits/`: Cantina (`report-cli-cantina-7e1ee899-54e4-4841-8c70-c73e667a0a39-2026-07-27-solana-foundation-payment-channels-9c97d575.pdf`).

Deployed devnet program inspected on 2026-12-09 (`solana program show --url devnet` and `solana program dump --url devnet`):

| Field | Value |
|---|---|
| Program ID | `CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX` |
| ProgramData | `CghQXkmw2F6p1exMETiZdNeUx9QGraWsNZ4eom1Cuiw1` |
| Upgrade authority | `FC2HWzdiw8U5mLu9trXWPDknuhwaVnaeCQu6pQySVSt3` |
| Last deployed slot | `525673191` |
| Binary SHA-256 (`pc-devnet.so`) | `6ff02253e17320c9c7c95e86fe8ee31d0fe0bcdec03511bc13eac4131d1231eb` (`92296` bytes) |
| ELF flags | `0x3` (SBPF v3; requires Agave 4.x or Surfpool, does not load on Agave 3.1.14) |

Note on `TREASURY_OWNER`: `program/payment_channels/src/constants.rs` compiles cluster-specific `TREASURY_OWNER` addresses (the sentinel `0xBE 0xEF ...` is restricted to `localnet`, and devnet/mainnet cluster builds bake in a cluster treasury owner). `distribute` on `SEALED` validates `ATA(TREASURY_OWNER, mint, token_program)`, whereas `withdrawPayer` refunds `deposit - settled` directly without requiring the cluster treasury account.

## Reproduce

Install `@solana/kit@8.6.0` and matching SPL token packages into an isolated temporary directory so TSIX lockfiles stay clean, then run [rs-03-payment-channels.mjs](rs-03-payment-channels.mjs) against Surfpool forked from devnet (`surfpool 1.5.0`):

```sh
mkdir -p /tmp/payment-channels-rs03-sdk
printf '{"name":"pc-rs03-spike","private":true,"type":"module"}\n' > /tmp/payment-channels-rs03-sdk/package.json
pnpm --dir /tmp/payment-channels-rs03-sdk add @solana/kit@8.6.0 @solana-program/token@0.18.0 @solana-program/system@0.16.0
node docs/research/rs-03-payment-channels.mjs --sdk-dir /tmp/payment-channels-rs03-sdk --url surfpool
```

The harness runs only against the local Surfpool fork with a generated fee payer; it refuses any other `--url` and reads no keypair files. Refusal matching lives in [rs-03-refusal.mjs](rs-03-refusal.mjs) (exact Payment Channels custom error codes) and is unit tested in `tools/scripts/test/rs03-refusal.test.mjs`.

## Observed test evidence

Executed via `node docs/research/rs-03-payment-channels.mjs --sdk-dir /tmp/payment-channels-rs03-sdk --url surfpool` against `CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX` loaded from Solana devnet into Surfpool (`http://127.0.0.1:18997`):

- Mint (6 decimals): `9gAieMq7qknTJKNd9ey7jK8LvFPCf6z3F2nD8bnte5P5`
- Payer ATA: `Hw3EdGUd8KiMMmMte8R6qsZfTBGTCNYqzt4SjZosWMny`
- Channel 1 PDA: `7j9DEySsUkoz87Lanp6cyF9BKRwJoooEE9BMmCDwMWKv`

| Check | Outcome | Observed signature or refusal |
|---|---|---|
| `open` channel 1 (`deposit=100000000`, `grace_period=4`s, self-CPI `Opened`) | Pass | `enx7JEU1nZDmFaUgdZXvdAEXTmNJtMrxNXq31GrJZZ29FDvXb2FSBMUgtiBzNyod9RxuScfGho4yEyCGkCBbN13` |
| `settle` Ed25519 voucher `30000000` (escrow stays `100000000`) | Pass | `3JibnJAX8WdJ6JpSiqdSMSpu6JwGJ8BzPgoVLz5fnvxCHj9QXaMCFnuS6zqQfXRj1e3HAKv3B7iHE6LPtq3c1QSo` |
| Replay voucher with same watermark `30000000` | Refused | `0xea` (`234`, `VoucherWatermarkNotMonotonic`) |
| Voucher exceeding deposit (`120000000 > 100000000`) | Refused | `0xeb` (`235`, `VoucherOverDeposit`) |
| Voucher signed by non-`authorized_signer` | Refused | `0xed` (`237`, `VoucherSignerMismatch`) |
| Expired voucher (`expires_at < now`) | Refused | `0xe9` (`233`, `VoucherExpired`) |
| Voucher bound to wrong channel PDA | Refused | `0xe8` (`232`, `VoucherChannelMismatch`) |
| `topUp` (`+50000000`, new `deposit=150000000`) | Pass | `csSxc5XE4AApjHFmZzBLiosm4kTnqt7bbavv3476Wmq5h5Nj4TyrsHhsxNNgXKHFUMGqAgH4yurheU4Eg3G2Fik` |
| `settle` cumulative voucher `110000000` after `topUp` | Pass | `3CinJyF6eQtjz4dBwKs5mPqvxYANaWPbJNjMXsQCTPq5mfCiwD22Nc8oh8CwUJBz1sWDry9R8W42iGaSaDz1CvWf` |
| Cooperative `settleAndSeal` with final voucher `120000000` (`OPEN -> SEALED`) | Pass | `2vdjuhntayJPmfnVG1mYVn7DHreMBsBSUh59U5oXqgeVBTQ8iz6qXx12KpkYUK4wPafuapGXVu81Ao4JVG8WEmg9` |
| `settle` after `SEALED` | Refused | `0x2` (`2`, `InvalidChannelStatus`) |
| Immediate `withdrawPayer` refund (`150000000 - 120000000 = 30000000` returned, `120000000` remains) | Pass | `5XJPCxHpHUW35tVYFnmjyaCvM7gqb7cughjivS8V4tfjvHfBryDTf3T7nzFgCGxiMsjB1pjF2qa3XMzSAxe5txHS` |
| Replay `withdrawPayer` | Refused | `0x8fc` (`2300`, `PayerAlreadyWithdrawn`) |
| Channel 2: `requestClose` (`OPEN -> CLOSING`, `closureStartedAt=1796787330`) | Pass | `4E365u38TphqbQgB4WLJMJjXnxMt6FANza7JcbPYST1WAh6mnQpdCw9n3mMX2U5tXkb7dtsEC6Bu4SDtCsK1HnDv` |
| Permissionless `seal` before `grace_period` expires | Refused | `0x899` (`2201`, `SealGracePeriodNotElapsed`) |
| Permissionless `seal` after grace (`surfnet_timeTravel` past deadline) | Pass | `5crdLZSFaDikzEUZCUUwjdP4mzotso3d6Lt61VDLL1hb9Dpja2UfU7hdaUdnYz3YqrYt6RxQRWnGjoq4hFd98iH5` |
| Forced close `withdrawPayer` refund (`80000000 - 25000000 = 55000000` returned) | Pass | `4eCZQJCZDdPUmcBXfFSeTtCg6AMm4Gc2W5TooTYCCNRpgSZScqqADtDty63Ty3CPSfz4rPLmUZAJ5TYw9ZJRyANa` |
| Channel 3: mid-grace `settleAndSeal` overrides `CLOSING -> SEALED` and clears `closure_started_at` | Pass | `2gfkRtMBKziJjK7swoE39sm7JSwoBpb8DdgAqNjxLVLSfVt4XkFnWWBHUkvmjzNRv6DZJpbbacXbfTurNLMGtgDf` |

## Spec questions: committed versus settled exposure and capacity release

1. **Escrowed ceiling vs settled exposure:** `open` (or `topUp`) moves `deposit` base units from the payer's token account into the channel PDA's escrow ATA (`ATA(channel, mint, token_program)`). `Channel.deposit` is the ceiling on all future vouchers, whereas `Channel.settled` is the highest cumulative Ed25519-signed voucher committed on-chain via `settle` or `settleAndSeal`. While `OPEN` or `CLOSING`, `Channel.deposit - Channel.settled` remains locked in escrow as **unresolved** exposure because the merchant (`payee`) can still settle newly issued vouchers up to `deposit` (including during the `requestClose` grace period).
2. **Three distinct watermarks (authoritative state vs raw token balance):** `Channel` maintains `deposit` (escrow ceiling), `settled` (irrevocable merchant/recipient entitlement), and `payout_watermark` (cumulative payouts actually sent to recipients by `distribute`, with `payout_watermark <= settled <= deposit`). The harness asserts `deposit` and `settled`, decodes but never asserts `payout_watermark`, and never calls `distribute`; the `payout_watermark <= settled <= deposit` invariant are from program source (`program/payment_channels/src/state/channel.rs`, `instructions/distribute.rs`), not exercised by the harness. Because `open` tolerates pre-existing lamports or third-party token transfers to the escrow ATA, off-chain services (`chain-indexer`, `payments-core`, `agent-control`) must compute commitments from `Channel` account fields rather than raw token account balances.
3. **Mapping to TSIX `Financial commitment` record (`system-design.md` section 0.4):**
   - While `OPEN` or `CLOSING`: `maximum = Channel.deposit`, `settled = max(Channel.settled, highest_issued_voucher_amount)`, and `unresolved = Channel.deposit - Channel.settled`.
   - Once `SEALED` and `withdrawPayer` (or terminal `distribute`) runs: `unresolved = 0`, `maximum = Channel.settled`, and closure evidence is the refund/distribution signature.
4. **How and when unused capacity is released:**
   - **Cooperative close (`settleAndSeal`):** `payee` optionally commits a final voucher and seals immediately (`OPEN/CLOSING -> SEALED`).
   - **Adversarial close (`requestClose` -> `seal`):** `payer` starts the `grace_period` timer (`CLOSING`); the merchant can still settle mid-grace (`settleAndSeal`), after which anyone can call permissionless `seal`.
   - **Immediate token refund (zero slot gate):** Once `SEALED`, either `withdrawPayer` (payer-signed, one-shot `payer_withdrawn_at` stamp) or `distribute` immediately transfers `deposit - settled` back to `payer_token_account`. No token refund or payout ever waits for `OPEN_SLOT_WINDOW` (`1,500` slots). The harness exercised only the `withdrawPayer` path; the `distribute` refund is from program source (`program/payment_channels/src/instructions/distribute.rs`), not exercised by the harness.
   - **Rent reclaim (`reclaim` or fast-path `distribute`):** Only deallocation of the 256-byte `Channel` PDA waits until `clock.slot > open_slot + 1500` so the per-incarnation seed `(payer, payee, mint, authorized_signer, salt, open_slot)` cannot repeat while historical vouchers remain valid. This `OPEN_SLOT_WINDOW` reclaim gate is from program source (`program/payment_channels/src/constants.rs`, `instructions/reclaim.rs`, `instructions/distribute.rs`), not exercised by the harness.
5. **Implication for `RS-10` (Experiment 3, shared exposure):** Opening a channel escrows tokens out of the payer ATA up front. If a Swig wallet (`RS-01`) funds both a direct transfer and a channel deposit of `60 + 50 = 110` from a `100` balance, the second debit fails by insufficient ATA funds, whereas if Swig holds `>= 110` tokens under a mutable `100` `TokenLimit` role, refunding `deposit - settled` via `withdrawPayer` restores token balance to the ATA **without** crediting back Swig's `TokenLimit` counter. `RS-10` (#42) must test this asymmetry directly alongside `AuthorizationLock`. This asymmetry is inferred from program source (`program/payment_channels/src/instructions/withdraw_payer.rs` transfers to the payer token account and has no Swig integration), not exercised by the harness, which does not use Swig.

## SDK and integration findings

1. **MIT license and clean Rust fit:** `solana-foundation/payment-channels` is **MIT**-licensed, audited by Cantina (July 2026), and its Rust client crate `payment_channels_client` (`0.1.0`) depends on Solana v3 crates (`solana-instruction ^3`, `solana-account ^3`, `solana-client ^3.0`), avoiding the Solana v4 / AGPL-3.0 issues seen in Swig.
2. **TypeScript client lag:** `@payment-channels/client` (`0.1.0`) in the upstream repo targets `@solana/kit ^6.1.0` and is not published on npm, whereas TSIX uses `@solana/kit@8.6.0`. As [rs-03-payment-channels.mjs](rs-03-payment-channels.mjs) demonstrates, TSIX can drive the program directly from `@solana/kit@8.6.0` (or regenerate a workspace TS client with Codama from `program/payment_channels/idl/payment_channels.json` under `ADR 0026`).
3. **Self-CPI events and Token-2022:** `open` (`Opened`) and `distribute` (`PayoutRedirected`) emit Anchor-compatible self-CPI events (`emit_event` discriminator `228`), and the program supports SPL Token and allowlisted Token-2022 mints directly (`Open`/`TopUp`/`WithdrawPayer`/`Distribute`).
