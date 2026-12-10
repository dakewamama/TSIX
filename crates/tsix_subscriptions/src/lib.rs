//! Solana Subscriptions adapter for TSIX recurring payments (PP-03).
//!
//! The adapter models the fixed keeper fee as a second destination inside the
//! plan amount. A plan collects `invoice_amount + keeper_fee` per period: the
//! merchant and the TSIX keeper are both whitelisted destinations, and the
//! keeper submits one partial transfer per share. The on-chain period cap is
//! the hard bound, so a second full collection in the same period is refused.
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

/// Classic SPL Token program used by the PP-03 proof and MVP plans.
pub const TOKEN_PROGRAM_ID: Address =
    solana_address::address!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");

/// The two shares of one full billing cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanShares {
    pub merchant: u64,
    pub keeper: u64,
}

impl PlanShares {
    pub const fn total(self) -> u64 {
        self.merchant + self.keeper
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
    pub fn pull_plan(&self, snapshot: &SubscriptionSnapshot) -> Result<PlanShares, PullError> {
        let shares = self.shares().map_err(|_| PullError::TermsMismatch)?;
        if snapshot.amount != shares.total() || snapshot.period_hours != self.period_hours {
            return Err(PullError::TermsMismatch);
        }
        let remaining = shares
            .total()
            .saturating_sub(snapshot.amount_pulled_in_period);
        if remaining == 0 {
            return Err(PullError::PeriodExhausted);
        }
        if remaining < shares.total() {
            return Err(PullError::PartialPeriod { remaining });
        }
        Ok(shares)
    }

    fn validate(&self) -> Result<(), PlanError> {
        if self.invoice_amount == 0 {
            return Err(PlanError::ZeroInvoice);
        }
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
            amount_pulled_in_period: subscription.amount_pulled_in_period,
            current_period_start_ts: subscription.current_period_start_ts,
            expires_at_ts: subscription.expires_at_ts,
        })
    }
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
}

/// Initializes the subscriber's `SubscriptionAuthority` for one mint.
pub fn init_subscription_authority_instruction(
    owner: Address,
    mint: Address,
    user_ata: Address,
) -> Instruction {
    let (subscription_authority, _) = SubscriptionAuthority::find_pda(&owner, &mint);
    let mut builder = InitSubscriptionAuthorityBuilder::new();
    builder
        .owner(owner)
        .subscription_authority(subscription_authority)
        .token_mint(mint)
        .user_ata(user_ata)
        .token_program(TOKEN_PROGRAM_ID);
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
        .token_program(TOKEN_PROGRAM_ID)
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
    #[error("plan amount overflow")]
    AmountOverflow,
    #[error("period hours must be between 1 and 8760")]
    InvalidPeriod,
    #[error("metadata URI is longer than 128 bytes")]
    MetadataTooLong,
    #[error("merchant and keeper destinations must differ")]
    DuplicateDestinations,
    #[error("live plan does not match the planned terms")]
    LivePlanMismatch,
    #[error("encoded account is invalid: {0}")]
    InvalidAccount(String),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PullError {
    #[error("subscription terms do not match the plan")]
    TermsMismatch,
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
        }
    }

    fn snapshot(pulled: u64) -> SubscriptionSnapshot {
        SubscriptionSnapshot {
            amount: 50_500_000,
            period_hours: 24,
            amount_pulled_in_period: pulled,
            current_period_start_ts: 1_700_000_000,
            expires_at_ts: 0,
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
    fn pull_plan_collects_the_full_cycle_or_nothing() {
        assert_eq!(
            spec().pull_plan(&snapshot(0)).unwrap(),
            spec().shares().unwrap()
        );
        assert_eq!(
            spec().pull_plan(&snapshot(50_500_000)),
            Err(PullError::PeriodExhausted)
        );
        assert_eq!(
            spec().pull_plan(&snapshot(50_000_000)),
            Err(PullError::PartialPeriod { remaining: 500_000 })
        );
    }

    #[test]
    fn pull_plan_rejects_mismatched_terms() {
        let mut wrong = snapshot(0);
        wrong.period_hours = 1;
        assert_eq!(spec().pull_plan(&wrong), Err(PullError::TermsMismatch));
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
        };
        let transfer = transfer_subscription_instruction(&accounts, 50_000_000);
        assert_eq!(transfer.program_id, SUBSCRIPTIONS_ID);
        assert_eq!(transfer.accounts[5].pubkey, addr(16));
        assert!(transfer.accounts[5].is_signer);

        let cancel = cancel_subscription_instruction(addr(13), addr(11), addr(10));
        assert_eq!(cancel.program_id, SUBSCRIPTIONS_ID);
    }
}
