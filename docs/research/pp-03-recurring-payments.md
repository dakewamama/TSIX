# PP-03 recurring payments adapter

- Issue [#66](https://github.com/dakewamama/TSIX/issues/66)
- Decision [ADR 0016](../adr/0016-recurring-subscriptions-vs-custom.md)
- Selection gate record [RS-02](rs-02-subscriptions.md)
- Recorded 2026-12-10

## Summary

`crates/tsix_subscriptions` wraps the Solana Subscriptions Rust client and proves the PP-03 billing cycle against the deployed program on a devnet fork:

- one plan period collects the merchant invoice and the keeper fee, each to its own whitelisted destination;
- a second full collection in the same period is refused on-chain with `400`;
- the next period collects again after the on-chain clock rolls over;
- a pull after cancellation expires is refused on-chain with `508`.

The crate only builds instructions and evaluates on-chain state. It never signs or submits, and it is not linked into a deployed binary.

## Keeper fee model

The program has no native fee split and plan terms are immutable, so `PP-03` folds the fee into the signed plan amount:

| Field | Value in the proof |
|---|---|
| Invoice | `50_000_000` base units |
| Keeper fee | `500_000` base units |
| Plan `amount_per_period` | `50_500_000` base units |
| `Plan.destinations[0]` | Merchant |
| `Plan.destinations[1]` | TSIX keeper |
| `Plan.pullers[0]` | TSIX keeper |

The keeper submits both shares of a cycle as two `TransferSubscription` instructions in one transaction (`PlanSpec::pull_cycle_instructions`): the invoice to the merchant associated token account and the fee to the keeper associated token account. They land or fail together, so a failure between them cannot leave a half-collected period. `PlanSpec::pull_plan` enforces full-cycle-or-nothing off-chain against the decoded plan, the decoded subscription and the cluster clock, and refuses a pull unless the whole cycle remains uncollected, so an invoice cannot be split across two collections. The program's own per-period cap remains the hard boundary and refuses a duplicate cycle with `400`.

`pull_plan` mirrors `TransferSubscription` in `solana-foundation/subscriptions@364a419`:

| Program rule | Source |
|---|---|
| Plan expired when `end_ts != 0 && now > end_ts` | `program/src/instructions/transfer_subscription.rs:46` |
| Subscription terms must equal plan terms (`created_at`, `amount`, `period_hours`) | `program/src/state/subscription_delegation.rs:102` |
| Cancelled when `expires_at_ts != 0 && now >= expires_at_ts` | `program/src/instructions/transfer_subscription.rs:83` |
| Period length is `period_hours * 3600`, checked | `program/src/instructions/create_plan.rs:41` |
| Refused before `current_period_start_ts` | `program/src/instructions/helpers/transfer_validation.rs:69` |
| Rollover skips whole elapsed periods in one step and resets the pulled amount | `program/src/instructions/helpers/transfer_validation.rs:75` |
| With a finite plan `end_ts`, the period start never advances to or past it | `program/src/instructions/helpers/transfer_validation.rs:81` |
| Available is `amount - pulled`, checked | `program/src/instructions/helpers/transfer_validation.rs:107` |

The Rust crate `subscriptions 0.5.0` is the generated client only; the rules above were read from the pinned program source.

Changing the fee for an existing plan means publishing a new plan; subscribers opt in again.

## Implementation

| Path | Purpose |
|---|---|
| `crates/tsix_subscriptions/src/lib.rs` | `PlanSpec`, `LivePlan`, `SubscriptionSnapshot`, pull policy, atomic cycle builder, instruction builders (SPL Token or Token-2022 per mint) |
| `crates/tsix_subscriptions/src/bin/pp03-encode.rs` | Test-only JSON to base64 instruction and account bridge |
| `tools/scripts/pp03-subscriptions.mjs` | Surfpool proof of collection, duplicate refusal, rollover and cancellation |
| `mise.toml` | `test:pp03` task |

## Provenance

| Component | Version | Pinned source | License |
|---|---|---|---|
| Solana Subscriptions program (`subscriptions-program`) | `0.5.0` (tag `program-v0.5.0`, deployed binary reports `0.5.0-beta.1`) | [`solana-foundation/subscriptions@364a419`](https://github.com/solana-foundation/subscriptions/tree/364a41976c33347d092902443bbec2def9227e75) | MIT |
| Rust client (`subscriptions`) | `0.5.0` (tag `rust-client-v0.5.0`, `5a347ff`) | [`solana-foundation/subscriptions@5a347ff`](https://github.com/solana-foundation/subscriptions/tree/5a347ffaa969036061d274d3c91e0277962e2b51) | MIT |

Deployed program inspected by [RS-02](rs-02-subscriptions.md):

| Field | Value |
|---|---|
| Program ID | `De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44` |
| Binary SHA-256 (ELF, 133280 bytes) | `2675ad1d2b5068d47fc5d169156cf4859a9c21c0406ce63e3828e3b7320fddbf` |
| Network | devnet, forked locally by Surfpool `1.5.0` |

The adapter pins `subscriptions = "=0.5.0"` so the client cannot drift to unreleased `main` instructions such as `ReclaimExcessRent`.

## On-chain proof

`tools/scripts/pp03-subscriptions.mjs` starts `surfpool start --network devnet --no-deploy` on throwaway ports, so it exercises the real devnet bytecode. It builds the mint, associated token accounts and SPL Token setup by hand and asks the Rust encoder for every Subscriptions instruction.

Run it with:

```sh
mise run test:pp03
```

The harness:

1. forks devnet and waits for the Subscriptions program account to be executable;
2. creates a mint and mints `500` tokens to the subscriber;
3. initializes the subscriber `SubscriptionAuthority`;
4. creates a plan with `amount_per_period = invoice + keeper fee`, two destinations and one puller;
5. subscribes, which snapshots the live `PlanTerms`;
6. decodes the live plan and subscription, reads the cluster clock, and asks the adapter for the cycle (`pull_cycle`, which runs `pull_plan`); sends both shares in one transaction and checks all three balances;
7. runs `pull_plan` on the freshly decoded on-chain state and expects the duplicate-cycle refusal, then simulates a duplicate on-chain pull, expecting `400`;
8. time travels past the period boundary, then collects the second cycle through the same adapter policy with the decoded on-chain values and the new clock, and checks the balances doubled;
9. cancels, time travels past `expires_at_ts`, and simulates a pull, expecting `508`.

Recorded run on 2026-12-10 (`surfpool 1.5.0`). This run predates the review fixes: it pulled the two shares in separate transactions, called `pull_plan` with hardcoded values for cycle one only, and sent cycle two without the adapter policy. The harness has since changed as described above and has not been rerun; `cycle_two` in the log below was not gated by `pull_plan`.

```text
PASS init_subscription_authority sa=6kGCmc1DGn5sUMKGxa6W7ZGLqYb2EZ2XP6J6CFVangK6 init_id=531413667
PASS create_plan plan=Fy3KfnRGcg6fWUDRVpij9v7KpXQhJXaRzd5Fak9nbQVT amount=50500000 period_hours=1
PASS subscribe subscription=An5a9fevpzvLjDhB7rVzpvP82kyhVCGHzQDPrwkGzeSp period_start=1796874713
PASS cycle_one invoice=50000000 keeper_fee=500000
REFUSED [PASS] double_collection error=400
PASS cycle_two invoice=100000000 keeper_fee=1000000
PASS cancel_subscription expires_at_ts=1796881913
REFUSED [PASS] pull_after_cancel error=508
ALL CHECKS PASSED
```

The keys and signatures are ephemeral to the throwaway fork. Every Subscriptions instruction in the run was produced by the Rust adapter. The harness uses `@solana/kit` from `apps/capstone-cli` only to build and submit transactions.

## Tests and CI

The hermetic tests run in `mise run test:rust`:

- the plan amount is the invoice plus the keeper fee;
- plan data whitelists both destinations and the keeper as the only puller;
- `CreatePlan` uses the derived plan PDA and the Subscriptions program;
- zero invoice, zero keeper fee, amount overflow (including `u64::MAX`), invalid period, long metadata and duplicate destinations are refused;
- the pull policy collects a full cycle, refuses an exhausted period and refuses a partial period;
- with literal timestamps, the pull policy refuses an exhausted period up to its last second, allows the first second of the next period, skips whole periods after a gap, caps rollover at the plan end, and refuses after plan expiry, after cancellation expiry and before the period starts;
- the cycle builder returns both transfers for one transaction and uses the mint's token program (SPL Token or Token-2022);
- `Subscribe` binds the live terms and refuses stale plan state;
- `TransferSubscription` and `CancelSubscription` target the Subscriptions program.

`mise run test:pp03` is separate from `mise run test` because it needs Surfpool and a devnet fork. Hosted CI for this repository is currently locked at the account level (GitHub billing), so the CI check cannot be shown green until the account owner clears the lock. The PP-03 acceptance box is therefore left open with that reason rather than checked.

## Limitations

- The adapter is not wired into `payments-core`. `PC-17` (#61) adopts it for the keeper job, dunning transitions and plan lifecycle.
- The keeper fee is a plan-level constant, not a per-invoice field. A different fee needs a new plan.
- `CancelSubscription` ends renewals at the period end, so a pull is still allowed until `expires_at_ts`. Immediate stop needs `CancelSubscriptionNow` or `RevokeSubscriptionAuthority`, which `PC-17` surfaces.
- The adapter does not sign. `payments-core` holds the keeper key and submits; subscriber and merchant signatures come from their own wallets.
