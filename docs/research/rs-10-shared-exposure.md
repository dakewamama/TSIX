# RS-10 shared exposure across a payment and a session

- Issue [#42](https://github.com/dakewamama/TSIX/issues/42)
- Companion formal analysis: [PR #192](https://github.com/dakewamama/TSIX/pull/192) (Lean proofs and Rust parity tests for the vault side)
- Recorded 2026-12-12

## Provenance

| Component | Version | Pinned source | License |
|---|---|---|---|
| Swig program (`swig`) | `3.0.0`, devnet program `swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB` | [`anagrambuild/swig-wallet@c6412783`](https://github.com/anagrambuild/swig-wallet/tree/c64127837995818ef5d1e161bbc367391a1b5765) | AGPL-3.0 |
| Swig TypeScript SDK (`@swig-wallet/kit`) | `3.0.0` | [`anagrambuild/swig-protocol-sdk@6e21dfda`](https://github.com/anagrambuild/swig-protocol-sdk/tree/6e21dfdababba54082810f3f79f84e98e01e1e07) | Apache-2.0 |
| Solana Kit (`@solana/kit`) | `2.3.0` | npm | Apache-2.0 |
| Payment Channels v1 (`payment_channels`) | `0.1.0`, devnet program `CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX` | [`solana-foundation/payment-channels@ab36e9b4`](https://github.com/solana-foundation/payment-channels/tree/ab36e9b4d07b7ccdc49f93986fa774fe9e4c5eba) | MIT |
| SPL Token program | devnet | `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA` | Apache-2.0 |
| Surfpool | `1.5.0` | local fork of devnet | Apache-2.0 |

Network: a local Surfpool fork of devnet on loopback. The harness never targets mainnet, reads no keypair files and generates an ephemeral fee payer.

## Reproduce

Install the pinned packages into an isolated temporary directory so TSIX lockfiles stay clean, then run [rs-10-shared-exposure.mjs](rs-10-shared-exposure.mjs):

```sh
mkdir -p /tmp/rs10-swig
printf '{"name":"rs10-swig","private":true,"type":"module"}\n' > /tmp/rs10-swig/package.json
pnpm --dir /tmp/rs10-swig add @swig-wallet/kit@3.0.0 @solana/kit@2.3.0 @solana-program/token@0.5.1 @solana-program/system@0.7.0
node docs/research/rs-10-shared-exposure.mjs --sdk-dir /tmp/rs10-swig --url surfpool
```

The harness refuses any `--url` other than `surfpool`. `--scenario` runs one case: `direct-then-session`, `session-then-direct`, `partial-settle` or `locks`.

The budget arithmetic used by the assertions is in [rs-10-budget.mjs](rs-10-budget.mjs) and is unit tested by [rs10-budget.test.mjs](../../tools/scripts/test/rs10-budget.test.mjs):

```sh
node --test tools/scripts/test/rs10-budget.test.mjs
```

Five cases pass: direct then session, session then direct, partial settle without limit credit, the vault comparison, and inflow handling.

## Observed test evidence

One run on 2026-12-12 against Surfpool `1.5.0`, mint `CgnZnuRxmQKLBAxLuGQAKMchfJPMi6n9euuu4EWCYAN8` (6 decimals). Each scenario creates a fresh Swig wallet with a root `All` role, an agent role with `TokenLimit` 100 units, `ProgramLimit` for the token program and Payment Channels, and a `ManageAuthorizationLocks` role for the lock case. Scenarios 1 to 3 fund the wallet with 200 units so the 100-unit role limit, not the token balance, is the binding constraint. Scenario 4 funds the wallet with 100 units.

Amounts are base units. Swig errors: `3011` is `TokenLimitExceeded`, `89` is `AuthorizationLockViolated` (Swig error enum at `c6412783`).

| Case | Observed result | Signature or refusal |
|---|---|---|
| 1. Direct 60 with the 100-unit role | Pass, merchant receives 60, role remaining 40 | `3uqfpmYk2RdZXCPgeBo5EL9dUgBYV6CDQs17hG2U2vSpQufyg7ekNgtszBZYZ2yceYzYpu6snkUR8nYN7QLKinCA` |
| 1. Open a 50-unit channel after the 60 direct | Refused `3011`, token balance unchanged, no channel account | Swig `0xbc3` |
| 2. Open a 50-unit channel first | Pass, escrow 50, role remaining 50 | `EGLtUhU3vyYPQ6NZAGz7mY8SMRvfkFewGoKxiVhbqUS3KJTZXFddXRLtbM7vjGa6NPzcAhLTj6hCRNAW2qBRfaW` |
| 2. Direct 60 after the 50 session | Refused `3011`, escrow and wallet unchanged | Swig `0xbc3` |
| 3. Open 50, then `settleAndSeal` 30 | Pass, `settled = 30000000`, channel `SEALED` | `2zrRpa4KS6XcYWV4WxHNSysXPCvBWTN3sQkj4Dx4E9FGJkZNgpxKprTxJyDBX37FsaiY3NeiQco8x9La3xhynmj6` |
| 3. `withdrawPayer` refund 20 | Pass, wallet 170, escrow 30, role remaining still 50 | `32fk5iMM9SUXTfuNXBKk5QxA6JpAUD2X91a6cC7w9VW4FQ2C3fvn1GdytFbs7mpcmhrDx9PFhhqfqY57u8ERKuCC` |
| 3. Direct 60 after the refund | Refused `3011` with 170 in the wallet and 50 left on the role | Swig `0xbc3` |
| 4. Lock 40 against the wallet token account | Pass, one active lock, role 2, amount 40 | `2oQ4STzXbxANUrTYUAxcdMqjXrwKQfLhBj9bPJ27jE12wKeTqqidxyMcfMfGoiCQHSEvgj98uRxR39jsBAY1KiNL` |
| 4. Other role spends 70 of 100 | Refused `89`, the spend would leave 30 below the 40 reserve | Swig `0x59` |
| 4. Other role spends 30 of 100 | Pass, wallet 70, lock still 40 | `2XkEJeW46L1aHHxMXEHywk7Z5J919GHZzqTsUetM27Xdc9FMyx7adb9pUrrL627EE96f9dwfW2s47E4JjgoHmTJn` |
| 4. Inflow of 20 (mirrors a refund), then spend 60 of 90 | Refused `89`, inflow neither raises nor releases the lock | Swig `0x59` |
| 4. Explicitly remove the lock | Pass, no locks stored | `3gcS8QPWbgjAixSdikUsKWuu6PXHiewxcXhaqwcswKawXBsyhSde2mkw5ZwuDsEV5DywiaS4SHfHaqkS7eQNAScy` |
| 4. Other role spends 60 after the remove | Pass, role spend 30 + 60 is within the 100 limit | `5KgPxEarghbAFGNFift5dK5tGALvHZ5apU9HCWuKr17Z95UisSkFR5XoD9x9YeHYbahgTSEHQNij9KvQGNStJAaM` |

## Answer

**One budget stays consistent only at the token-account outflow.** A direct payment and a Payment Channels `open` both move tokens out of the same Swig wallet token account, so Swig charges both against the same per-role, per-mint `TokenLimit`. With a 100-unit role, a 60-unit direct payment leaves 40, and the 50-unit session is refused with `3011`. Reversed, the 50-unit session leaves 50, and the 60-unit direct payment is refused. The two operations do not need a shared coordinator to stay within the budget; Swig's outflow accounting is the single enforcement point.

Each limit has its own mechanism:

| Limit | Mechanism | What it enforces |
|---|---|---|
| Shared 100-unit budget | Swig `TokenLimit` on the agent role | Cumulative outflow from the wallet token account across direct payments and session deposits |
| Session ceiling | Payment Channels `Channel.deposit` | The maximum cumulative voucher the payee can settle |
| Settled exposure | Payment Channels `Channel.settled` | The voucher amount committed on-chain |
| Unused session capacity | Payment Channels `withdrawPayer` after `SEALED` | Returns `deposit - settled` to the payer token account |
| Reserved funds for a payee | Swig `AuthorizationLock` | Holds other roles off a reserved asset balance until expiry or explicit removal |

**A session refund does not restore the shared Swig budget.** In case 3, the wallet is funded with 200, the session escrows 50, 30 settles and 20 returns. The token account ends at 170, but the agent role still has 50 of its 100 units left, because Swig charged the 50-unit outflow and never credits an inflow. A 60-unit direct payment is refused despite 170 tokens in the account. The vault accounting in the formal model would release the 20 and leave 70, so the same payment fits. The live Swig path is conservative; it does not reuse refunded session capacity until the role's limit resets or an authority changes it.

**`AuthorizationLock` is a manual hold, not releasable shared capacity.** A lock reserves an amount on one asset account and blocks every role other than its creator from taking that account below the reserve. The creator may spend through its own lock, which captures the lock, and unused capacity stays reserved until the creator explicitly removes the lock. Inflows do not raise or release a lock. In case 4, a 40-unit lock blocks a 70-unit spend from a 100-unit balance, allows 30, keeps the full 40 reserved after a 20-unit inflow, blocks a 60-unit spend from 90, and only the explicit `RemoveAuthorizationLockV1` frees the reserve. This is card-authorization semantics, not a per-session budget that settles and releases automatically.

## Decision boundary

The live evidence closes the RS-10 question for the Swig plus Payment Channels path:

1. A single Swig role limit does keep direct payments and session deposits inside one budget, because both are outflows.
2. A Payment Channels refund restores tokens but not Swig capacity. The platform must not model a refunded session as automatically returning spendable budget.
3. `AuthorizationLock` should not be used to model a session cap. It is an explicit reservation with manual release, and its creator can spend through it.

For RS-12 and X-02, there are three consistent choices:

- **Conservative reuse:** keep the Swig limit as consumed until reset, and show the refund only as token balance in the mirror. Sessions that settle below their ceiling do not free budget in the same window. This is the smallest change and matches the live behavior.
- **Explicit authority update:** after a channel seals and refunds, an authorized role updates the agent role's `TokenLimit` to credit the unused amount. This is an on-chain administrative action, auditable, and not automatic.
- **Vault design:** if the platform needs automatic release, it must use the vault accounting from the formal spending-authority work, which releases `deposit - settled` at settlement. RS-12 owns that choice.

The off-chain mirror must keep Swig's limit remaining and Payment Channels' `deposit`, `settled` and `unresolved` as separate authoritative fields. A refund changes the channel's unresolved amount and the token balance, not the Swig limit.

## Limits of the evidence

- The harness runs on a local Surfpool fork of devnet. It does not broadcast to devnet and does not use mainnet.
- Scenarios 1 to 3 overfund the token account relative to the 100-unit role so the Swig limit is the binding constraint. The 200-unit funding is deliberate; a 100-unit wallet would fail the second debit with token-program `InsufficientFunds` before Swig's limit check.
- The session uses SPL Token. Payment Channels also supports allowlisted Token-2022 mints, which RS-03 covers.
- The harness settles with `settleAndSeal` and refunds with `withdrawPayer`; it does not call `distribute` or exercise `payout_watermark`.
- The harness does not run the off-chain policy mirror. It records the accounting rule the mirror must implement, and the unit test pins that rule.
- Hosted CI is billing-locked. The evidence above is from a local run; `mise run test:scripts` includes the new unit test.
