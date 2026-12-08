# RS-02 Solana Subscriptions selection gate

- Issue [#34](https://github.com/dakewamama/TSIX/issues/34)
- Proposed decision [ADR 0016](../adr/0016-recurring-subscriptions-vs-custom.md)
- Recorded 2026-12-08

## Provenance

| Component | Version | Pinned source | License |
|---|---|---|---|
| Solana Subscriptions program (`subscriptions-program`) | `0.5.0` deployed (`0.5.0-beta.1` reported in binary, `main` post-`0.5.0`) | [`solana-foundation/subscriptions@454b2e9d`](https://github.com/solana-foundation/subscriptions/tree/454b2e9deeff221fbbb722dd7d2e1b330a7432a9) | MIT |
| Rust client (`subscriptions`) | `0.5.0` | [`solana-foundation/subscriptions@454b2e9d`](https://github.com/solana-foundation/subscriptions/tree/454b2e9deeff221fbbb722dd7d2e1b330a7432a9) | MIT |
| TypeScript client (`@solana/subscriptions`) | `0.6.0-beta.1` (`latest` `0.5.0`, beta targets `@solana/kit@^8.5.0`) | [`solana-foundation/subscriptions@454b2e9d`](https://github.com/solana-foundation/subscriptions/tree/454b2e9deeff221fbbb722dd7d2e1b330a7432a9) | MIT |

Audits recorded in `solana-foundation/subscriptions/audits/AUDIT_STATUS.md`: Cantina baseline `d6b3a5dc7ab18c4168441af733c81ab0a599d414` (`report-cli-cantina-a1f6fc40-7817-446d-bb88-abd0f2b96106-2026-07-30-solana-foundation-subscriptions.pdf`, remediation verified through `debb4f75ff7571218b39de3b633074dd843e70db`), plus two prior Cantina reports shipped in `audits/`.

Deployed devnet program inspected on 2026-12-08 (`solana program show --url devnet`):

| Field | Value |
|---|---|
| Program ID | `De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44` |
| ProgramData | `HaYb5J9eXooZuNzN3z6TfuzVDcaTfiDdDPWCFtexFfMg` |
| Upgrade authority | `FC2HWzdiw8U5mLu9trXWPDknuhwaVnaeCQu6pQySVSt3` |
| Last deployed slot | `506642674` |
| Data length | `133280` bytes |

## Reproduce

Install `@solana/subscriptions@0.6.0-beta.1` and matching Solana Kit dependencies in a temporary directory outside the repository so TSIX lockfiles stay clean, then run [rs-02-subscriptions.mjs](rs-02-subscriptions.mjs) against Surfpool forked from devnet (`surfpool 1.5.0`, allowing `surfnet_timeTravel` across 1-hour `Plan` windows):

```sh
mkdir -p /tmp/subscriptions-rs02-sdk
printf '{"name":"subscriptions-rs02-spike","private":true,"type":"module"}\n' > /tmp/subscriptions-rs02-sdk/package.json
pnpm --dir /tmp/subscriptions-rs02-sdk add @solana/subscriptions@0.6.0-beta.1 @solana/kit@8.6.0 @solana/kit-plugin-rpc@0.18.0 @solana/kit-plugin-signer@0.18.0 @solana-program/token@0.18.0 @solana-program/token-2022@0.20.1 @solana-program/system@0.16.0
node docs/research/rs-02-subscriptions.mjs --sdk-dir /tmp/subscriptions-rs02-sdk --url surfpool
```

To run the real-time checks directly against Solana devnet with a funded payer keypair (skipping only the 1-hour `Plan` rollover step):

```sh
node docs/research/rs-02-subscriptions.mjs --sdk-dir /tmp/subscriptions-rs02-sdk --url devnet --payer /path/to/payer.json
```

## Observed test evidence

Executed via `node docs/research/rs-02-subscriptions.mjs --sdk-dir /tmp/subscriptions-rs02-sdk --url surfpool` against `De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44` loaded from Solana devnet into Surfpool (`http://127.0.0.1:18998`):

- Mint (6 decimals): `8uozbaRyLwn4Jmck9HpMctRhhGdb2fFJx9dd5iLxX587`
- Subscriber ATA: `2YwEYUmRCEExRp8R8aGT7eEYYTwB4HSVmh7fvBs5h5z4`
- `SubscriptionAuthority` PDA: `gofJ4LpDyqdoC9RcoaVKi1pSyc6DphVDStVr9dKsX2N`

| Check | Outcome | Observed signature or refusal |
|---|---|---|
| Initialize `SubscriptionAuthority` (`u64::MAX` ATA delegate) | Pass | `N7xm62wheXan3pXWoqNHTf94Cc2JjEXy4GUyQRnkR3xJwjwuHJ3AHC8oFbGwhjnxqaKZKa1k4ckYxAQdPH8yTCu` |
| Coexist `FixedDelegation` + `RecurringDelegation` + `SubscriptionDelegation` on one ATA | Pass | `4E35P53AnKbcdDNC876JJQwU83jP53bSqqbE9zNAWh3QWTW4AGo65GYruk6BiwP7Nsrie98KyQVueQdoG58hgg1F`, `33jXxBfH3Nvk8ZqqXLuKMwJE5gp6ouWfGX7tttASQgP5uk3eTFg1uFYUs6db639a4WsJVnqJaUVpHTAvTaCzXRFS` |
| `FixedDelegation` (`30000000`): pull `20000000` | Pass | `4wG6NyNxZ7f2bMms6J3wb611ZoLPhX1Je3fGgdWkJ27BQ1Uz1BYh1zvHKbCSym6kDDbBpkvCBQxZ9H2WUyfFdtzr` |
| `FixedDelegation`: pull `15000000` over remaining `10000000` | Refused | `0x12c` (`300`, `AmountExceedsLimit`) |
| `FixedDelegation`: unauthorized caller pull | Refused | `0x82` (`130`, `Unauthorized`) |
| `FixedDelegation`: immediate delegator `RevokeDelegation` | Pass | `5bZthwqEvbmSnGztWGEqnvinkXoHdX4qPoR1QWVzpM55M6ZWXJzEm7vJSYoHYJRZxLRLzEx9Hhg4Fjwb7kWHLgWZ` |
| `RecurringDelegation` (`40000000` / `4`s): pull `30000000` | Pass | `4szbbyVcj4NMdJnKyJ5E3ejrCQApJ2QsTmVHdFVpiWw3MeLGZeRVZVbBn9wkvA7S4Ymn5y4khTHRnxEL9pN5cqfR` |
| `RecurringDelegation`: pull `20000000` in same period | Refused | `0x190` (`400`, `AmountExceedsPeriodLimit`) |
| `RecurringDelegation`: pull `30000000` after period rollover | Pass | `3CvtUv1rV31qPJdoZXaQquq75yZxcjDxecbK7FsQTn1L8XwiMQ8ZgsTUYaDP1RbWzfQvJJUAhHSNTkuZW29uKeTa` |
| `RecurringDelegation`: immediate delegator `RevokeDelegation` | Pass | `3XmHzGkHT1usVxq4HpqUUdc7TAMfP2zBXa5Dx5kvV7g4cxK3nPcJvmg3a4wkDbPMYnoG8E1RBUEit8gGVNtgApBn` |
| `Plan` (`50000000` / `1`h) pull `25000000` by whitelisted keeper + self-CPI event | Pass | `32jB7kZVc7Xqb4w7aFHAzvDD9gjDwwNqA338z4qj5ttywuEgBqa1bp2gd2aWfxE7L5XfavZJ1U8geqcgZe2VjXH8` |
| `Plan`: pull by unapproved caller | Refused | `0x82` (`130`, `Unauthorized`) |
| `Plan`: pull to unwhitelisted destination owner | Refused | `0x1fa` (`506`, `UnauthorizedDestination`) |
| Unilateral `CancelSubscription`: sets `expiresAtTs=1796702981` (period end) | Pass | `4dQcSzeFzoCWGro3b8VXyMfcxKGe2htdohPqWmYj56wfM3ngXraX1Li8WFvRwqSUhGkFfECjHp9Cg6QZnTfPBV2q` |
| `Plan`: pull remaining `25000000` inside cancelled grace period | Pass | `2bmmTxJfSMRKjo4TVhSvGPEyWpvFg5m28mMu4QYSwWMbDtJ9iSJhu8sNM5gvZJ26EbcQPbw5DSiFbD34bNRrkkm2` |
| `RevokeDelegation` on cancelled subscription before period end | Refused | `0x1fe` (`510`, `SubscriptionNotCancelled`) |
| `Plan`: pull after `expiresAtTs` via `surfnet_timeTravel` | Refused | `0x1fc` (`508`, `SubscriptionCancelled`) |
| `RevokeDelegation` on cancelled subscription after `expiresAtTs` | Pass | `226Ceaot8gNuAQqwghvsyuxVS3oR5qHmnjamG6P6ush8F1x2zqnYhPnyYHxYGnVJBNzEfn4TczgFmpv3rehwjguT` |
| Dual-signed `CancelSubscriptionNow` (Plan 2) | Pass | `3idmopyHnAhPCZVXuPRrFhg99VqcYHHNAHFFbhy4drPdRBkxeUoMpPdEEhvrP5jES1S1wMntT3oLy78PQP3dGvHb` |
| `Plan 2`: immediate pull after `CancelSubscriptionNow` + immediate revoke | Refused / Pass | Pull refused `0x1fc` (`508`); close `2FVQzkbYxTrVhFBnBsV9WQPKLqQtHS1G6KTq455zNK84i4WXvGKrrHYfb9i8EHBZUyJbBNkL8wD6D2iRhe67YwHz` |
| Foreign SPL `Approve` overwrites ATA delegate to `GRvsmdmAxXdgWdtffpgY7goXaqJutgig3XPprfjg7iRn` | Pass | `3QWQQaE3qrsgXCZkvzKEdHHjDyemwmNsYr5Ezi1PD4fZKqtfqGmpswe33Mf2aYHxkySZftGhM8bMZvV4HtkYbyKt` |
| `Plan 3`: pull after foreign delegate overwrite (`amountPulledInPeriod` stays `0`) | Refused | `0x4` (`4`, SPL Token `OwnerMismatch`) |
| `RevokeSubscriptionAuthority`: closes SA PDA while preserving foreign delegate | Pass | `Xr9BaCAtE8dPQv6rZXeou9X6B9VkrubeRkXC9M8qMhAHZAu99bTPvu3aWhJYoYycWjxoQbZi52UESS4DPyHxxKZ` |

## Semantic comparison: Solana Subscriptions vs Swig vs custom SubVault / SubAuthority

| Dimension | Solana Subscriptions (`De1egAF...avR44`) | Swig (`swigypW...HLdbQMB`) | Custom `SubVault` / `SubAuthority` in `tsix_payments` |
|---|---|---|---|
| Custody model | Non-custodial in subscriber ATA via single `SubscriptionAuthority` PDA (`u64::MAX` delegate); supports unlimited concurrent delegations without overwrite | Swig smart-wallet ATA holds funds (no SPL delegate slot needed) | `SubVault`: subscriber prefunds escrow PDA; `SubAuthority`: single SPL delegate on subscriber ATA |
| Time unit & period math | Unix clock seconds (`period_length_s` for direct recurring; `period_hours * 3600` for `Plan`). `validate_recurring_transfer` advances whole periods without carry-over accumulation and allows multiple partial draws up to `amount_per_period` per cycle | Slot-aligned windows `(current_slot / window) * window` via `TokenRecurringLimit` | Custom cycle tracking in seconds; intended one `collect_subscription` per cycle |
| Plan terms & price-hike guard | `Plan` stores immutable `PlanTerms` (`amount`, `period_hours`, `created_at`), snapshotted into `SubscriptionDelegation` and re-verified on every pull (`check_plan_terms`) | No merchant Plan registry or subscriber opt-in snapshot | Separate `Plan` and `Subscription` PDAs per spec |
| Cancellation & revocation | Direct `FixedDelegation` / `RecurringDelegation`: immediate delegator `RevokeDelegation`. `Plan` subscription: `CancelSubscription` keeps current-period pull rights until `expires_at_ts`; `CancelSubscriptionNow` cuts off immediately with dual subscriber + merchant signatures; `RevokeSubscriptionAuthority` unilaterally revokes ATA delegation across the mint | `RemoveAuthorityV1` removes any agent role immediately (unless authorization-locked) | Custom cancel behavior under TSIX control |
| Foreign delegate overwrite | Fails cleanly (`0x4`) without mutating delegation accounting; `payments-core` marks `past_due` and prompts re-approval | Immune to SPL delegate overwrite (Swig owns the wallet ATA) | `SubVault` immune; `SubAuthority` identical SPL constraint |
| Destination & caller controls | `Plan` whitelists up to 4 destination **owners** and up to 4 authorized `pullers` (`payments-core` River keeper fits `pullers`) | Destination limit binds to specific destination **ATA** (`TokenDestinationLimit`) | Merchant settlement owner + permissionless crank with keeper fee |
| Keeper fees | No native keeper fee split; authorized `pullers` pull gross `amount` | No keeper fee split | Native keeper fee in `collect_subscription` |
| Token-2022 & Transfer Hooks | SPL Token and Token-2022 supported, including Transfer Hooks via ephemeral `TransferContext` PDA | SPL Token and Token-2022 supported; does not publish `TransferContext` | Must be written, tested, and audited inside `tsix_payments` |
| Indexer events | Anchor-compatible self-CPI `emit_event` (`0x1d9acb512ea545e4`) with typed event schemas in IDL | No `emit_cpi!` events (requires instruction decoding) | `emit_cpi!` events |
| Workspace & license fit | MIT license; TS SDK `0.6.0-beta.1` targets `@solana/kit@^8.5.0` (matches TSIX `8.6.0`); Rust crate `0.5.0` targets Solana v3 crates | `swig` / `swig-sdk` are AGPL-3.0 on `solana-sdk 4.0.1`; TS SDK targets `@solana/kit 2.x` | Owned by TSIX; requires full design, fuzzing, and third-party audit |

## Provenance and integration findings

1. **Direct TSIX workspace compatibility:** Unlike Swig (evaluated in [rs-01-swig.md](rs-01-swig.md)), Solana Subscriptions is **MIT**-licensed across program and SDKs, its Rust client (`subscriptions 0.5.0`) builds on Solana v3 (`solana-instruction 3.1`, `solana-account-info ~3.1`), and `@solana/subscriptions@0.6.0-beta.1` pairs directly with TSIX's `@solana/kit@8.6.0`.
2. **Binary vs `main` delta:** `CHANGELOG.md` notes that the deployed binary reports `0.5.0-beta.1` (commit `364a419`), while `solana-foundation/subscriptions@454b2e9d` adds unreleased `ReclaimExcessRent` (discriminator `18`). TSIX integration in `PP-03` / `PC-17` should target `0.5.0` semantics (which already include `CancelSubscriptionNow`, `RevokeSubscriptionAuthority`, Token-2022 Transfer Hooks, and self-CPI events) and verify reproducible build provenance (`solana-verify`) before mainnet readiness (`X-07`).
3. **Billing-agreement boundary:** Because `transfer_subscription` permits partial/multiple draws up to `PlanTerms.amount` per cycle and has no native keeper fee split, `payments-core` (`PC-17`) retains the canonical billing agreement, invoice schedule, dunning state machine (`active -> past_due -> canceled`), and River periodic keeper job acting as an authorized `Plan` puller, while Solana Subscriptions provides the audited on-chain delegation and pull enforcement.
