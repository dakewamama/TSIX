use anchor_lang::prelude::*;
use anchor_spl::token::{self, Mint, Token, TokenAccount, TransferChecked};

mod state;
pub use state::*;

declare_id!("6gAuXVUMBZEojWvoeN38kfj4fpGXURkpktxkmXS8hobe");

const BPS_SCALE: u128 = 10_000;

#[program]
pub mod tsix_payments {
    use super::*;

    pub fn initialize_config(ctx: Context<InitializeConfig>, fee_bps: u16) -> Result<()> {
        require!(u128::from(fee_bps) < BPS_SCALE, PaymentError::InvalidFee);
        ctx.accounts.config.set_inner(PayConfig {
            mint: ctx.accounts.mint.key(),
            treasury: ctx.accounts.treasury.key(),
            treasury_owner: ctx.accounts.treasury.owner,
            fee_bps,
            bump: ctx.bumps.config,
        });
        Ok(())
    }

    pub fn register_merchant(ctx: Context<RegisterMerchant>) -> Result<()> {
        ctx.accounts.merchant.set_inner(Merchant {
            authority: ctx.accounts.authority.key(),
            destination: ctx.accounts.destination.key(),
            bump: ctx.bumps.merchant,
        });
        Ok(())
    }

    pub fn create_intent(
        ctx: Context<CreateIntent>,
        intent_id: [u8; 16],
        gross: u64,
        expires_at: i64,
        reference: Pubkey,
    ) -> Result<()> {
        require!(gross > 0, PaymentError::ZeroAmount);
        require!(
            Clock::get()?.unix_timestamp < expires_at,
            PaymentError::Expired
        );
        require_keys_neq!(reference, Pubkey::default(), PaymentError::InvalidReference);
        let config = &ctx.accounts.config;
        let fee = u64::try_from(u128::from(gross) * u128::from(config.fee_bps) / BPS_SCALE)
            .map_err(|_| error!(PaymentError::InvalidFee))?;
        require!(fee < gross, PaymentError::InvalidFee);
        ctx.accounts.intent.set_inner(PaymentIntent {
            merchant: ctx.accounts.merchant.key(),
            intent_id,
            mint: config.mint,
            destination: ctx.accounts.merchant.destination,
            treasury: config.treasury,
            gross,
            fee,
            expires_at,
            reference,
            status: IntentStatus::Open,
            bump: ctx.bumps.intent,
        });
        Ok(())
    }

    pub fn pay_intent(ctx: Context<PayIntent>) -> Result<()> {
        let a = &mut *ctx.accounts;
        require!(
            a.intent.status == IntentStatus::Open,
            PaymentError::IntentNotOpen
        );
        require!(
            Clock::get()?.unix_timestamp < a.intent.expires_at,
            PaymentError::Expired
        );
        let net = a
            .intent
            .gross
            .checked_sub(a.intent.fee)
            .filter(|&v| v > 0)
            .ok_or_else(|| error!(PaymentError::InvalidFee))?;
        a.transfer_to(&a.destination, net)?;
        if a.intent.fee > 0 {
            a.transfer_to(&a.treasury, a.intent.fee)?;
        }
        a.intent.status = IntentStatus::Paid;
        let event = IntentPaid {
            intent: a.intent.key(),
            merchant: a.merchant.key(),
            payer: a.payer.key(),
            mint: a.mint.key(),
            reference: a.intent.reference,
            merchant_amount: net,
            treasury_amount: a.intent.fee,
        };
        emit_cpi!(event);
        Ok(())
    }

    pub fn cancel_intent(ctx: Context<CancelIntent>) -> Result<()> {
        require!(
            ctx.accounts.intent.status == IntentStatus::Open,
            PaymentError::IntentNotOpen
        );
        ctx.accounts.intent.status = IntentStatus::Cancelled;
        Ok(())
    }
}

#[derive(Accounts)]
pub struct InitializeConfig<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(constraint = program.programdata_address()? == Some(program_data.key()) @ PaymentError::WrongBootstrapAuthority)]
    pub program: Program<'info, program::TsixPayments>,
    #[account(constraint = program_data.upgrade_authority_address == Some(authority.key()) @ PaymentError::WrongBootstrapAuthority)]
    pub program_data: Account<'info, ProgramData>,
    #[account(init, payer = authority, space = 8 + PayConfig::INIT_SPACE, seeds = [b"config"], bump)]
    pub config: Account<'info, PayConfig>,
    pub mint: Account<'info, Mint>,
    #[account(constraint = treasury.mint == mint.key() @ PaymentError::WrongMint)]
    pub treasury: Account<'info, TokenAccount>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct RegisterMerchant<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(seeds = [b"config"], bump = config.bump)]
    pub config: Account<'info, PayConfig>,
    #[account(
        constraint = destination.owner == authority.key() @ PaymentError::WrongTokenAuthority,
        constraint = destination.mint == config.mint @ PaymentError::WrongMint,
        constraint = destination.key() != config.treasury @ PaymentError::AliasedTokenAccounts
    )]
    pub destination: Account<'info, TokenAccount>,
    #[account(init, payer = authority, space = 8 + Merchant::INIT_SPACE, seeds = [b"merchant", authority.key().as_ref()], bump)]
    pub merchant: Account<'info, Merchant>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(intent_id: [u8; 16])]
pub struct CreateIntent<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(seeds = [b"config"], bump = config.bump)]
    pub config: Account<'info, PayConfig>,
    #[account(has_one = authority, seeds = [b"merchant", authority.key().as_ref()], bump = merchant.bump)]
    pub merchant: Account<'info, Merchant>,
    #[account(init, payer = authority, space = 8 + PaymentIntent::INIT_SPACE, seeds = [b"intent", merchant.key().as_ref(), &intent_id], bump)]
    pub intent: Account<'info, PaymentIntent>,
    pub system_program: Program<'info, System>,
}

#[event_cpi]
#[derive(Accounts)]
pub struct PayIntent<'info> {
    pub payer: Signer<'info>,
    #[account(seeds = [b"config"], bump = config.bump)]
    pub config: Box<Account<'info, PayConfig>>,
    #[account(seeds = [b"merchant", merchant.authority.as_ref()], bump = merchant.bump)]
    pub merchant: Box<Account<'info, Merchant>>,
    #[account(mut, has_one = merchant, seeds = [b"intent", merchant.key().as_ref(), &intent.intent_id], bump = intent.bump)]
    pub intent: Box<Account<'info, PaymentIntent>>,
    #[account(address = intent.mint, constraint = mint.key() == config.mint @ PaymentError::WrongMint)]
    pub mint: Box<Account<'info, Mint>>,
    /// CHECK: The key links the signed transaction to the stored reference.
    #[account(address = intent.reference)]
    pub reference: UncheckedAccount<'info>,
    #[account(
        mut,
        constraint = source.owner == payer.key() @ PaymentError::WrongTokenAuthority,
        constraint = source.mint == mint.key() @ PaymentError::WrongMint,
        constraint = source.key() != intent.destination && source.key() != intent.treasury @ PaymentError::AliasedTokenAccounts
    )]
    pub source: Box<Account<'info, TokenAccount>>,
    #[account(
        mut, address = intent.destination,
        constraint = destination.owner == merchant.authority @ PaymentError::WrongTokenAuthority,
        constraint = destination.mint == mint.key() @ PaymentError::WrongMint
    )]
    pub destination: Box<Account<'info, TokenAccount>>,
    #[account(
        mut, address = intent.treasury,
        constraint = treasury.key() == config.treasury @ PaymentError::AliasedTokenAccounts,
        constraint = treasury.owner == config.treasury_owner @ PaymentError::WrongTokenAuthority,
        constraint = treasury.mint == mint.key() @ PaymentError::WrongMint
    )]
    pub treasury: Box<Account<'info, TokenAccount>>,
    pub token_program: Program<'info, Token>,
}

impl<'info> PayIntent<'info> {
    fn transfer_to(&self, destination: &Account<'info, TokenAccount>, amount: u64) -> Result<()> {
        token::transfer_checked(
            CpiContext::new(
                self.token_program.key(),
                TransferChecked {
                    from: self.source.to_account_info(),
                    mint: self.mint.to_account_info(),
                    to: destination.to_account_info(),
                    authority: self.payer.to_account_info(),
                },
            ),
            amount,
            self.mint.decimals,
        )
    }
}

#[derive(Accounts)]
pub struct CancelIntent<'info> {
    pub authority: Signer<'info>,
    #[account(has_one = authority, seeds = [b"merchant", authority.key().as_ref()], bump = merchant.bump)]
    pub merchant: Account<'info, Merchant>,
    #[account(mut, has_one = merchant, seeds = [b"intent", merchant.key().as_ref(), &intent.intent_id], bump = intent.bump)]
    pub intent: Account<'info, PaymentIntent>,
}

#[error_code]
pub enum PaymentError {
    #[msg("Only this program's upgrade authority can initialize payment configuration")]
    WrongBootstrapAuthority,
    #[msg("The fee must leave a positive merchant credit")]
    InvalidFee,
    #[msg("The payment amount must be positive")]
    ZeroAmount,
    #[msg("The payment deadline has passed")]
    Expired,
    #[msg("The payment reference must be a valid non-default address")]
    InvalidReference,
    #[msg("The payment intent is not open")]
    IntentNotOpen,
    #[msg("The account has a different mint")]
    WrongMint,
    #[msg("The token account has a different owner")]
    WrongTokenAuthority,
    #[msg("The payment requires distinct configured token accounts")]
    AliasedTokenAccounts,
}
