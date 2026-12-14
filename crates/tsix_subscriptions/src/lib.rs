//! Solana Subscriptions adapter for TSIX recurring payments (PP-03).
//!
//! The adapter models the fixed keeper fee as a second destination inside the
//! plan amount. A plan collects `invoice_amount + keeper_fee` per period: the
//! merchant and the TSIX keeper are both whitelisted destinations, and the
//! keeper submits both shares as two transfers in one atomic transaction
//! ([`PlanSpec::pull_cycle_instructions`]). The on-chain period cap is the hard
//! bound, so a second full collection in the same period is refused.
//!
//! The module only builds instructions and evaluates on-chain state. It never
//! signs or submits, and it is not linked into a deployed binary.

use solana_address::Address;
use solana_instruction::Instruction;
use subscriptions::{
    accounts::{EventAuthority, Plan, SubscriptionAuthority, SubscriptionDelegation},
    instructions::{
        CancelSubscriptionBuilder, CreatePlanBuilder, InitSubscriptionAuthorityBuilder,
        SubscribeBuilder, TransferSubscriptionBuilder,
    },
    types::{PlanData, PlanTerms, SubscribeData, TransferData},
    SUBSCRIPTIONS_ID,
};
use thiserror::Error;

/// Maximum period accepted by the deployed program.
pub const MAX_PLAN_PERIOD_HOURS: u64 = 8_760;

/// Maximum metadata URI length in the plan account.
pub const MAX_METADATA_URI_LEN: usize = 128;

/// Seconds per plan hour, as the program converts `period_hours`.
pub const SECS_PER_HOUR: u64 = 3_600;

/// Classic SPL Token program.
pub const TOKEN_PROGRAM_ID: Address =
    solana_address::address!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");

/// SPL Token-2022 program.
pub const TOKEN_2022_PROGRAM_ID: Address =
    solana_address::address!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");

/// The token program that owns a mint. The program refuses a transfer whose
/// token program does not own the mint and both token accounts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TokenProgram {
    #[default]
    Spl,
    Token2022,
}

impl TokenProgram {
    pub const fn id(self) -> Address {
        match self {
            Self::Spl => TOKEN_PROGRAM_ID,
            Self::Token2022 => TOKEN_2022_PROGRAM_ID,
        }
    }
}

impl TryFrom<Address> for TokenProgram {
    type Error = PlanError;

    fn try_from(id: Address) -> Result<Self, Self::Error> {
        if id == TOKEN_PROGRAM_ID {
            Ok(Self::Spl)
        } else if id == TOKEN_2022_PROGRAM_ID {
            Ok(Self::Token2022)
        } else {
            Err(PlanError::UnsupportedTokenProgram)
        }
    }
}

/// The two shares of one full billing cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanShares {
    pub merchant: u64,
    pub keeper: u64,
}

impl PlanShares {
    pub fn total(self) -> Result<u64, PlanError> {
        self.merchant
            .checked_add(self.keeper)
            .ok_or(PlanError::AmountOverflow)
    }
}

/// The immutable terms the merchant wants to publish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSpec {
    pub owner: Address,
    pub plan_id: u64,
    pub mint: Address,
    pub invoice_amount: u64,
    pub keeper_fee: u64,
    pub period_hours: u64,
    pub merchant_destination: Address,
    pub keeper_destination: Address,
    pub keeper_puller: Address,
    pub metadata_uri: String,
}

impl PlanSpec {
    /// Per-period amount the subscriber authorizes: invoice plus keeper fee.
    pub fn amount_per_period(&self) -> Result<u64, PlanError> {
        if self.invoice_amount == 0 {
            return Err(PlanError::ZeroInvoice);
        }
        self.invoice_amount
            .checked_add(self.keeper_fee)
            .ok_or(PlanError::AmountOverflow)
    }

    pub fn shares(&self) -> Result<PlanShares, PlanError> {
        self.validate()?;
        Ok(PlanShares {
            merchant: self.invoice_amount,
            keeper: self.keeper_fee,
        })
    }

    pub fn plan_pda(&self) -> Address {
        Plan::find_pda(&self.owner, self.plan_id).0
    }

    /// Builds the `CreatePlan` instruction. The program sets `created_at`.
    pub fn create_plan_instruction(&self) -> Result<Instruction, PlanError> {
        let mut builder = CreatePlanBuilder::new();
        builder
            .merchant(self.owner)
            .plan_pda(self.plan_pda())
            .token_mint(self.mint)
            .plan_data(self.plan_data()?);
        Ok(builder.instruction())
    }

    pub fn plan_data(&self) -> Result<PlanData, PlanError> {
        self.validate()?;
        let mut destinations = [Address::default(); 4];
        destinations[0] = self.merchant_destination;
        destinations[1] = self.keeper_destination;
        let mut pullers = [Address::default(); 4];
        pullers[0] = self.keeper_puller;
        let mut metadata_uri = [0u8; MAX_METADATA_URI_LEN];
        metadata_uri[..self.metadata_uri.len()].copy_from_slice(self.metadata_uri.as_bytes());

        Ok(PlanData {
            plan_id: self.plan_id,
            mint: self.mint,
            terms: PlanTerms {
                amount: self.amount_per_period()?,
                period_hours: self.period_hours,
                created_at: 0,
            },
            end_ts: 0,
            destinations,
            pullers,
            metadata_uri,
        })
    }

    /// Full-cycle policy: collect the invoice and the fee, or collect nothing.
    /// This is what keeps an invoice from being split across two collections.
    ///
    /// `now` is the cluster `Clock::unix_timestamp` the pull will execute at.
    /// The checks follow `TransferSubscription` in the order the program runs
    /// them, so a pull this refuses is one the program would refuse or one that
    /// would leave the period half collected.
    pub fn pull_plan(
        &self,
        live: &LivePlan,
        snapshot: &SubscriptionSnapshot,
        now: i64,
    ) -> Result<PlanShares, PullError> {
        let shares = self.shares()?;
        let total = shares.total()?;
        if live.mint != self.mint || live.amount != total || live.period_hours != self.period_hours
        {
            return Err(PullError::TermsMismatch);
        }
        if live.end_ts != 0 && now > live.end_ts {
            return Err(PullError::PlanExpired);
        }
        if snapshot.created_at != live.created_at
            || snapshot.amount != live.amount
            || snapshot.period_hours != live.period_hours
        {
            return Err(PullError::TermsMismatch);
        }
        if snapshot.expires_at_ts != 0 && now >= snapshot.expires_at_ts {
            return Err(PullError::SubscriptionCancelled);
        }
        let period = snapshot.period_at(live.end_ts, now)?;
        let remaining = snapshot
            .amount
            .checked_sub(period.amount_pulled)
            .ok_or(PullError::PulledExceedsAmount)?;
        if remaining == 0 {
            return Err(PullError::PeriodExhausted);
        }
        if remaining < total {
            return Err(PullError::PartialPeriod { remaining });
        }
        Ok(shares)
    }

    /// Both shares of one cycle as two transfers for a single transaction.
    /// Sent together they land or fail together, so a failure cannot leave a
    /// half-collected period that [`Self::pull_plan`] would then refuse.
    pub fn pull_cycle_instructions(
        &self,
        live: &LivePlan,
        snapshot: &SubscriptionSnapshot,
        now: i64,
        accounts: &CycleAccounts,
    ) -> Result<(PlanShares, [Instruction; 2]), PullError> {
        let shares = self.pull_plan(live, snapshot, now)?;
        if accounts.plan != live.plan_pda() || accounts.mint != live.mint {
            return Err(PullError::TermsMismatch);
        }
        let merchant = transfer_subscription_instruction(
            &accounts.share(accounts.merchant_ata),
            shares.merchant,
        );
        let keeper =
            transfer_subscription_instruction(&accounts.share(accounts.keeper_ata), shares.keeper);
        Ok((shares, [merchant, keeper]))
    }

    fn validate(&self) -> Result<(), PlanError> {
        if self.invoice_amount == 0 {
            return Err(PlanError::ZeroInvoice);
        }
        if self.keeper_fee == 0 {
            return Err(PlanError::ZeroKeeperFee);
        }
        self.amount_per_period()?;
        if self.period_hours == 0 || self.period_hours > MAX_PLAN_PERIOD_HOURS {
            return Err(PlanError::InvalidPeriod);
        }
        if self.metadata_uri.len() > MAX_METADATA_URI_LEN {
            return Err(PlanError::MetadataTooLong);
        }
        if self.merchant_destination == self.keeper_destination {
            return Err(PlanError::DuplicateDestinations);
        }
        Ok(())
    }
}

/// Live plan state decoded from the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LivePlan {
    pub owner: Address,
    pub plan_id: u64,
    pub bump: u8,
    pub mint: Address,
    pub amount: u64,
    pub period_hours: u64,
    pub created_at: i64,
    pub end_ts: i64,
}

impl LivePlan {
    pub fn decode(data: &[u8]) -> Result<Self, PlanError> {
        let plan =
            Plan::from_bytes(data).map_err(|err| PlanError::InvalidAccount(err.to_string()))?;
        Ok(Self {
            owner: plan.owner,
            plan_id: plan.data.plan_id,
            bump: plan.bump,
            mint: plan.data.mint,
            amount: plan.data.terms.amount,
            period_hours: plan.data.terms.period_hours,
            created_at: plan.data.terms.created_at,
            end_ts: plan.data.end_ts,
        })
    }

    pub fn plan_pda(&self) -> Address {
        Plan::find_pda(&self.owner, self.plan_id).0
    }
}

/// Live subscription state decoded from the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubscriptionSnapshot {
    pub amount: u64,
    pub period_hours: u64,
    pub created_at: i64,
    pub amount_pulled_in_period: u64,
    pub current_period_start_ts: i64,
    pub expires_at_ts: i64,
}

impl SubscriptionSnapshot {
    pub fn decode(data: &[u8]) -> Result<Self, PlanError> {
        let subscription = SubscriptionDelegation::from_bytes(data)
            .map_err(|err| PlanError::InvalidAccount(err.to_string()))?;
        Ok(Self {
            amount: subscription.terms.amount,
            period_hours: subscription.terms.period_hours,
            created_at: subscription.terms.created_at,
            amount_pulled_in_period: subscription.amount_pulled_in_period,
            current_period_start_ts: subscription.current_period_start_ts,
            expires_at_ts: subscription.expires_at_ts,
        })
    }

    /// The period the program will bill at `now`, after its own rollover.
    ///
    /// Mirrors `validate_recurring_transfer` in program-v0.5.0: whole elapsed
    /// periods are skipped in one step and the pulled amount resets, and with a
    /// finite plan `end_ts` the start never advances to or past it.
    pub fn period_at(&self, plan_end_ts: i64, now: i64) -> Result<BillingPeriod, PullError> {
        let period_length = self
            .period_hours
            .checked_mul(SECS_PER_HOUR)
            .ok_or(PullError::ArithmeticOverflow)?;
        let period_length = i64::try_from(period_length).map_err(|_| PullError::InvalidPeriod)?;
        if period_length == 0 {
            return Err(PullError::InvalidPeriod);
        }
        let current = BillingPeriod {
            start_ts: self.current_period_start_ts,
            amount_pulled: self.amount_pulled_in_period,
        };
        if now < current.start_ts {
            return Err(PullError::NotStarted);
        }
        let elapsed = now
            .checked_sub(current.start_ts)
            .ok_or(PullError::ArithmeticOverflow)?;
        if elapsed < period_length {
            return Ok(current);
        }
        let candidate = advance(current.start_ts, elapsed, period_length)?;
        if plan_end_ts == 0 || candidate < plan_end_ts {
            return Ok(BillingPeriod {
                start_ts: candidate,
                amount_pulled: 0,
            });
        }
        let last_billable = plan_end_ts
            .checked_sub(1)
            .ok_or(PullError::ArithmeticOverflow)?;
        if last_billable < current.start_ts {
            return Ok(current);
        }
        let span = last_billable
            .checked_sub(current.start_ts)
            .ok_or(PullError::ArithmeticOverflow)?;
        let last_start = advance(current.start_ts, span, period_length)?;
        if last_start > current.start_ts {
            return Ok(BillingPeriod {
                start_ts: last_start,
                amount_pulled: 0,
            });
        }
        Ok(current)
    }
}

fn advance(start: i64, span: i64, period_length: i64) -> Result<i64, PullError> {
    span.checked_div(period_length)
        .ok_or(PullError::InvalidPeriod)?
        .checked_mul(period_length)
        .and_then(|increment| start.checked_add(increment))
        .ok_or(PullError::ArithmeticOverflow)
}

/// The billing period a pull at a given time falls into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BillingPeriod {
    pub start_ts: i64,
    pub amount_pulled: u64,
}

/// The accounts a keeper needs to pull one share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubscriptionAccounts {
    pub subscription: Address,
    pub plan: Address,
    pub subscription_authority: Address,
    pub delegator: Address,
    pub delegator_ata: Address,
    pub receiver_ata: Address,
    pub caller: Address,
    pub mint: Address,
    pub token_program: TokenProgram,
}

/// The accounts a keeper needs to pull both shares of one cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleAccounts {
    pub subscription: Address,
    pub plan: Address,
    pub subscription_authority: Address,
    pub delegator: Address,
    pub delegator_ata: Address,
    pub merchant_ata: Address,
    pub keeper_ata: Address,
    pub caller: Address,
    pub mint: Address,
    pub token_program: TokenProgram,
}

impl CycleAccounts {
    fn share(&self, receiver_ata: Address) -> SubscriptionAccounts {
        SubscriptionAccounts {
            subscription: self.subscription,
            plan: self.plan,
            subscription_authority: self.subscription_authority,
            delegator: self.delegator,
            delegator_ata: self.delegator_ata,
            receiver_ata,
            caller: self.caller,
            mint: self.mint,
            token_program: self.token_program,
        }
    }
}

/// Initializes the subscriber's `SubscriptionAuthority` for one mint.
pub fn init_subscription_authority_instruction(
    owner: Address,
    mint: Address,
    user_ata: Address,
    token_program: TokenProgram,
) -> Instruction {
    let (subscription_authority, _) = SubscriptionAuthority::find_pda(&owner, &mint);
    let mut builder = InitSubscriptionAuthorityBuilder::new();
    builder
        .owner(owner)
        .subscription_authority(subscription_authority)
        .token_mint(mint)
        .user_ata(user_ata)
        .token_program(token_program.id());
    builder.instruction()
}

pub fn subscription_authority_pda(owner: Address, mint: Address) -> Address {
    SubscriptionAuthority::find_pda(&owner, &mint).0
}

/// Binds a subscriber to the live plan terms and creates the delegation.
pub fn subscribe_instruction(
    spec: &PlanSpec,
    subscriber: Address,
    live: &LivePlan,
    subscription_authority_init_id: i64,
) -> Result<(Instruction, Address), PlanError> {
    if live.owner != spec.owner
        || live.plan_id != spec.plan_id
        || live.mint != spec.mint
        || live.amount != spec.amount_per_period()?
        || live.period_hours != spec.period_hours
    {
        return Err(PlanError::LivePlanMismatch);
    }

    let plan_pda = live.plan_pda();
    let (subscription_pda, _) = SubscriptionDelegation::find_pda(&plan_pda, &subscriber);
    let subscription_authority = subscription_authority_pda(subscriber, spec.mint);
    let event_authority = EventAuthority::find_pda().0;

    let mut builder = SubscribeBuilder::new();
    builder
        .subscriber(subscriber)
        .merchant(spec.owner)
        .plan_pda(plan_pda)
        .subscription_pda(subscription_pda)
        .subscription_authority_pda(subscription_authority)
        .event_authority(event_authority)
        .self_program(SUBSCRIPTIONS_ID)
        .subscribe_data(SubscribeData {
            plan_id: live.plan_id,
            plan_bump: live.bump,
            expected_mint: live.mint,
            expected_amount: live.amount,
            expected_period_hours: live.period_hours,
            expected_created_at: live.created_at,
            expected_subscription_authority_init_id: subscription_authority_init_id,
        });
    Ok((builder.instruction(), subscription_pda))
}

/// Builds one partial pull against a subscription.
pub fn transfer_subscription_instruction(
    accounts: &SubscriptionAccounts,
    amount: u64,
) -> Instruction {
    debug_assert!(amount > 0, "a zero transfer would be refused on-chain");
    let mut builder = TransferSubscriptionBuilder::new();
    builder
        .subscription_pda(accounts.subscription)
        .plan_pda(accounts.plan)
        .subscription_authority(accounts.subscription_authority)
        .delegator_ata(accounts.delegator_ata)
        .receiver_ata(accounts.receiver_ata)
        .caller(accounts.caller)
        .token_mint(accounts.mint)
        .token_program(accounts.token_program.id())
        .event_authority(EventAuthority::find_pda().0)
        .self_program(SUBSCRIPTIONS_ID)
        .transfer_data(TransferData {
            amount,
            delegator: accounts.delegator,
            mint: accounts.mint,
        });
    builder.instruction()
}

/// Ends renewals at the current period end.
pub fn cancel_subscription_instruction(
    subscriber: Address,
    plan: Address,
    subscription: Address,
) -> Instruction {
    let mut builder = CancelSubscriptionBuilder::new();
    builder
        .subscriber(subscriber)
        .plan_pda(plan)
        .subscription_pda(subscription)
        .event_authority(EventAuthority::find_pda().0)
        .self_program(SUBSCRIPTIONS_ID);
    builder.instruction()
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlanError {
    #[error("invoice amount must be greater than zero")]
    ZeroInvoice,
    #[error("keeper fee must be greater than zero")]
    ZeroKeeperFee,
    #[error("plan amount overflow")]
    AmountOverflow,
    #[error("period hours must be between 1 and 8760")]
    InvalidPeriod,
    #[error("metadata URI is longer than 128 bytes")]
    MetadataTooLong,
    #[error("merchant and keeper destinations must differ")]
    DuplicateDestinations,
    #[error("token program is neither SPL Token nor Token-2022")]
    UnsupportedTokenProgram,
    #[error("live plan does not match the planned terms")]
    LivePlanMismatch,
    #[error("encoded account is invalid: {0}")]
    InvalidAccount(String),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PullError {
    #[error(transparent)]
    Plan(#[from] PlanError),
    #[error("subscription terms do not match the plan")]
    TermsMismatch,
    #[error("plan has expired")]
    PlanExpired,
    #[error("subscription cancelled and past its last period")]
    SubscriptionCancelled,
    #[error("subscription period has not started")]
    NotStarted,
    #[error("period hours do not convert to a valid period length")]
    InvalidPeriod,
    #[error("amount pulled in period exceeds the period amount")]
    PulledExceedsAmount,
    #[error("period arithmetic overflow")]
    ArithmeticOverflow,
    #[error("subscription has already collected for this period")]
    PeriodExhausted,
    #[error("subscription has only {remaining} base units left this period")]
    PartialPeriod { remaining: u64 },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(byte: u8) -> Address {
        Address::new_from_array([byte; 32])
    }

    fn spec() -> PlanSpec {
        PlanSpec {
            owner: addr(1),
            plan_id: 7,
            mint: addr(2),
            invoice_amount: 50_000_000,
            keeper_fee: 500_000,
            period_hours: 24,
            merchant_destination: addr(3),
            keeper_destination: addr(4),
            keeper_puller: addr(5),
            metadata_uri: "https://tsix.example/plans/pro".to_string(),
        }
    }

    fn live() -> LivePlan {
        LivePlan {
            owner: addr(1),
            plan_id: 7,
            bump: 255,
            mint: addr(2),
            amount: 50_500_000,
            period_hours: 24,
            created_at: 1_700_000_000,
            end_ts: 0,
        }
    }

    const START: i64 = 1_700_000_000;
    const DAY: i64 = 86_400;

    fn snapshot(pulled: u64) -> SubscriptionSnapshot {
        SubscriptionSnapshot {
            amount: 50_500_000,
            period_hours: 24,
            created_at: 1_700_000_000,
            amount_pulled_in_period: pulled,
            current_period_start_ts: START,
            expires_at_ts: 0,
        }
    }

    fn cycle_accounts() -> CycleAccounts {
        CycleAccounts {
            subscription: addr(10),
            plan: spec().plan_pda(),
            subscription_authority: addr(12),
            delegator: addr(13),
            delegator_ata: addr(14),
            merchant_ata: addr(15),
            keeper_ata: addr(17),
            caller: addr(5),
            mint: addr(2),
            token_program: TokenProgram::Spl,
        }
    }

    #[test]
    fn plan_amount_includes_the_keeper_fee() {
        assert_eq!(spec().amount_per_period().unwrap(), 50_500_000);
        assert_eq!(
            spec().shares().unwrap(),
            PlanShares {
                merchant: 50_000_000,
                keeper: 500_000,
            }
        );
    }

    #[test]
    fn plan_data_whitelists_both_destinations_and_the_keeper() {
        let data = spec().plan_data().unwrap();
        assert_eq!(data.terms.amount, 50_500_000);
        assert_eq!(data.destinations[0], addr(3));
        assert_eq!(data.destinations[1], addr(4));
        assert_eq!(data.destinations[2], Address::default());
        assert_eq!(data.pullers[0], addr(5));
        assert_eq!(data.pullers[1], Address::default());
        assert_eq!(&data.metadata_uri[..30], b"https://tsix.example/plans/pro");
        assert_eq!(data.metadata_uri[30], 0);
    }

    #[test]
    fn create_plan_uses_the_derived_pda_and_program() {
        let instruction = spec().create_plan_instruction().unwrap();
        assert_eq!(instruction.program_id, SUBSCRIPTIONS_ID);
        assert_eq!(instruction.accounts[0].pubkey, addr(1));
        assert!(instruction.accounts[0].is_signer);
        assert_eq!(instruction.accounts[1].pubkey, spec().plan_pda());
        assert!(!instruction.accounts[1].is_signer);
        assert!(instruction.accounts[1].is_writable);
    }

    #[test]
    fn plan_validation_rejects_zero_invoice_overflow_and_long_metadata() {
        let mut zero = spec();
        zero.invoice_amount = 0;
        assert_eq!(zero.amount_per_period(), Err(PlanError::ZeroInvoice));

        let mut overflow = spec();
        overflow.keeper_fee = u64::MAX;
        assert_eq!(overflow.amount_per_period(), Err(PlanError::AmountOverflow));

        let mut long = spec();
        long.metadata_uri = "x".repeat(129);
        assert_eq!(long.plan_data(), Err(PlanError::MetadataTooLong));

        let mut duplicate = spec();
        duplicate.keeper_destination = duplicate.merchant_destination;
        assert_eq!(duplicate.plan_data(), Err(PlanError::DuplicateDestinations));
    }

    #[test]
    fn plan_validation_rejects_zero_keeper_fee() {
        let mut zero = spec();
        zero.keeper_fee = 0;
        assert_eq!(zero.plan_data(), Err(PlanError::ZeroKeeperFee));
        assert_eq!(zero.shares(), Err(PlanError::ZeroKeeperFee));
    }

    #[test]
    fn plan_validation_rejects_overflow_at_u64_max() {
        let mut max = spec();
        max.invoice_amount = u64::MAX;
        max.keeper_fee = 1;
        assert_eq!(max.shares(), Err(PlanError::AmountOverflow));
        assert_eq!(max.plan_data(), Err(PlanError::AmountOverflow));
        assert_eq!(
            max.pull_plan(&live(), &snapshot(0), START),
            Err(PullError::Plan(PlanError::AmountOverflow))
        );

        let shares = PlanShares {
            merchant: u64::MAX,
            keeper: 1,
        };
        assert_eq!(shares.total(), Err(PlanError::AmountOverflow));
        assert_eq!(
            PlanShares {
                merchant: u64::MAX - 1,
                keeper: 1,
            }
            .total(),
            Ok(u64::MAX)
        );
    }

    #[test]
    fn pull_plan_collects_the_full_cycle_or_nothing() {
        let now = START + 60;
        assert_eq!(
            spec().pull_plan(&live(), &snapshot(0), now).unwrap(),
            spec().shares().unwrap()
        );
        assert_eq!(
            spec().pull_plan(&live(), &snapshot(50_500_000), now),
            Err(PullError::PeriodExhausted)
        );
        assert_eq!(
            spec().pull_plan(&live(), &snapshot(50_000_000), now),
            Err(PullError::PartialPeriod { remaining: 500_000 })
        );
    }

    #[test]
    fn pull_plan_refuses_an_exhausted_period_until_the_last_second() {
        assert_eq!(
            spec().pull_plan(&live(), &snapshot(50_500_000), START + DAY - 1),
            Err(PullError::PeriodExhausted)
        );
    }

    #[test]
    fn pull_plan_allows_the_first_second_of_the_next_period() {
        let now = START + DAY;
        assert_eq!(
            snapshot(50_500_000).period_at(0, now).unwrap(),
            BillingPeriod {
                start_ts: START + DAY,
                amount_pulled: 0,
            }
        );
        assert_eq!(
            spec().pull_plan(&live(), &snapshot(50_500_000), now),
            Ok(spec().shares().unwrap())
        );
        assert_eq!(
            spec().pull_plan(&live(), &snapshot(50_000_000), now),
            Ok(spec().shares().unwrap())
        );
    }

    #[test]
    fn pull_plan_skips_whole_periods_after_a_gap() {
        let now = START + 3 * DAY + 7_200;
        assert_eq!(
            snapshot(50_500_000).period_at(0, now).unwrap(),
            BillingPeriod {
                start_ts: START + 3 * DAY,
                amount_pulled: 0,
            }
        );
        assert_eq!(
            spec().pull_plan(&live(), &snapshot(50_500_000), now),
            Ok(spec().shares().unwrap())
        );
    }

    #[test]
    fn period_never_advances_to_or_past_the_plan_end() {
        let end = START + 2 * DAY;
        assert_eq!(
            snapshot(50_500_000).period_at(end, end).unwrap(),
            BillingPeriod {
                start_ts: START + DAY,
                amount_pulled: 0,
            }
        );
        let mut ending = live();
        ending.end_ts = end;
        assert_eq!(
            spec().pull_plan(&ending, &snapshot(50_500_000), end),
            Ok(spec().shares().unwrap())
        );
        assert_eq!(
            spec().pull_plan(&ending, &snapshot(0), end + 1),
            Err(PullError::PlanExpired)
        );
    }

    #[test]
    fn pull_plan_refuses_after_cancellation_expires() {
        let mut cancelled = snapshot(0);
        cancelled.expires_at_ts = START + DAY;
        assert_eq!(
            spec().pull_plan(&live(), &cancelled, START + DAY - 1),
            Ok(spec().shares().unwrap())
        );
        assert_eq!(
            spec().pull_plan(&live(), &cancelled, START + DAY),
            Err(PullError::SubscriptionCancelled)
        );
    }

    #[test]
    fn pull_plan_refuses_before_the_period_starts() {
        assert_eq!(
            spec().pull_plan(&live(), &snapshot(0), START - 1),
            Err(PullError::NotStarted)
        );
    }

    #[test]
    fn pull_plan_reports_pulled_above_the_period_amount() {
        assert_eq!(
            spec().pull_plan(&live(), &snapshot(u64::MAX), START),
            Err(PullError::PulledExceedsAmount)
        );
    }

    #[test]
    fn period_at_reports_overflow_instead_of_wrapping() {
        let mut huge = snapshot(0);
        huge.period_hours = u64::MAX;
        assert_eq!(huge.period_at(0, START), Err(PullError::ArithmeticOverflow));

        let mut late = snapshot(0);
        late.period_hours = 1;
        late.current_period_start_ts = i64::MAX - 3_600;
        assert_eq!(
            late.period_at(0, i64::MAX),
            Ok(BillingPeriod {
                start_ts: i64::MAX,
                amount_pulled: 0,
            })
        );

        let mut too_long = snapshot(0);
        too_long.period_hours = u64::MAX / SECS_PER_HOUR;
        assert_eq!(too_long.period_at(0, START), Err(PullError::InvalidPeriod));
    }

    #[test]
    fn pull_plan_rejects_mismatched_terms() {
        let mut wrong = snapshot(0);
        wrong.period_hours = 1;
        assert_eq!(
            spec().pull_plan(&live(), &wrong, START),
            Err(PullError::TermsMismatch)
        );

        let mut stale = snapshot(0);
        stale.created_at += 1;
        assert_eq!(
            spec().pull_plan(&live(), &stale, START),
            Err(PullError::TermsMismatch)
        );

        let mut repriced = live();
        repriced.amount += 1;
        assert_eq!(
            spec().pull_plan(&repriced, &snapshot(0), START),
            Err(PullError::TermsMismatch)
        );
    }

    #[test]
    fn pull_cycle_builds_both_transfers_for_one_transaction() {
        let (shares, [merchant, keeper]) = spec()
            .pull_cycle_instructions(&live(), &snapshot(0), START, &cycle_accounts())
            .unwrap();
        assert_eq!(shares, spec().shares().unwrap());
        assert_eq!(merchant.program_id, SUBSCRIPTIONS_ID);
        assert_eq!(merchant.accounts[4].pubkey, addr(15));
        assert_eq!(keeper.accounts[4].pubkey, addr(17));
        assert_eq!(merchant.accounts[7].pubkey, TOKEN_PROGRAM_ID);
        assert_eq!(&merchant.data[1..9], &50_000_000u64.to_le_bytes());
        assert_eq!(&keeper.data[1..9], &500_000u64.to_le_bytes());

        assert_eq!(
            spec().pull_cycle_instructions(
                &live(),
                &snapshot(50_000_000),
                START,
                &cycle_accounts()
            ),
            Err(PullError::PartialPeriod { remaining: 500_000 })
        );

        let mut wrong_plan = cycle_accounts();
        wrong_plan.plan = addr(11);
        assert_eq!(
            spec().pull_cycle_instructions(&live(), &snapshot(0), START, &wrong_plan),
            Err(PullError::TermsMismatch)
        );
    }

    #[test]
    fn token_program_is_chosen_per_mint() {
        assert_eq!(TokenProgram::default().id(), TOKEN_PROGRAM_ID);
        assert_eq!(
            TokenProgram::try_from(TOKEN_2022_PROGRAM_ID),
            Ok(TokenProgram::Token2022)
        );
        assert_eq!(
            TokenProgram::try_from(addr(9)),
            Err(PlanError::UnsupportedTokenProgram)
        );

        let init = init_subscription_authority_instruction(
            addr(6),
            addr(2),
            addr(14),
            TokenProgram::Token2022,
        );
        assert!(init
            .accounts
            .iter()
            .any(|account| account.pubkey == TOKEN_2022_PROGRAM_ID));

        let mut accounts = cycle_accounts();
        accounts.token_program = TokenProgram::Token2022;
        let (_, [merchant, _]) = spec()
            .pull_cycle_instructions(&live(), &snapshot(0), START, &accounts)
            .unwrap();
        assert_eq!(merchant.accounts[7].pubkey, TOKEN_2022_PROGRAM_ID);
    }

    #[test]
    fn subscribe_binds_the_live_terms() {
        let (instruction, subscription) =
            subscribe_instruction(&spec(), addr(6), &live(), 42).unwrap();
        assert_eq!(instruction.program_id, SUBSCRIPTIONS_ID);
        assert_eq!(
            subscription,
            SubscriptionDelegation::find_pda(&spec().plan_pda(), &addr(6)).0
        );
        let mut stale = live();
        stale.amount += 1;
        assert_eq!(
            subscribe_instruction(&spec(), addr(6), &stale, 42),
            Err(PlanError::LivePlanMismatch)
        );
    }

    #[test]
    fn transfer_and_cancel_use_the_subscriptions_program() {
        let accounts = SubscriptionAccounts {
            subscription: addr(10),
            plan: addr(11),
            subscription_authority: addr(12),
            delegator: addr(13),
            delegator_ata: addr(14),
            receiver_ata: addr(15),
            caller: addr(16),
            mint: addr(2),
            token_program: TokenProgram::Spl,
        };
        let transfer = transfer_subscription_instruction(&accounts, 50_000_000);
        assert_eq!(transfer.program_id, SUBSCRIPTIONS_ID);
        assert_eq!(transfer.accounts[5].pubkey, addr(16));
        assert!(transfer.accounts[5].is_signer);

        let cancel = cancel_subscription_instruction(addr(13), addr(11), addr(10));
        assert_eq!(cancel.program_id, SUBSCRIPTIONS_ID);
    }
}
