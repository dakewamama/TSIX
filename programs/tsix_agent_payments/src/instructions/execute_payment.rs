use anchor_lang::{prelude::*, Discriminator};
use anchor_spl::token_interface::{
    transfer_checked, Mint, TokenAccount, TokenInterface, TransferChecked,
};

use crate::{
    constants::{AGENT_SEED, RECEIPT_SEED, TEST_MINT},
    error::ErrorCode,
    events::PaymentExecuted,
    state::{AgentRegistration, PaymentReceipt},
    utils::{create_pda, is_initialized_by_program, write_account},
};

/// IX-02 accounts.
#[derive(Accounts)]
#[instruction(payment_id: [u8; 16])]
pub struct ExecutePayment<'info> {
    /// CHECK: Organization owner. Must sign (REQ-05), pays rent and authorizes the transfer.
    #[account(mut, signer @ ProgramError::MissingRequiredSignature)]
    pub owner: UncheckedAccount<'info>,
    /// CHECK: Registered agent. Must sign (REQ-06); registration checked in the handler.
    #[account(signer @ ProgramError::MissingRequiredSignature)]
    pub agent: UncheckedAccount<'info>,
    /// CHECK: AgentRegistration PDA `["agent", owner, agent]`; verified by `verify_registration`.
    pub registration: UncheckedAccount<'info>,
    /// CHECK: PaymentReceipt PDA `["receipt", owner, payment_id]`, created by this instruction.
    #[account(mut, seeds = [RECEIPT_SEED, owner.key().as_ref(), payment_id.as_ref()], bump)]
    pub receipt: UncheckedAccount<'info>,
    pub mint: InterfaceAccount<'info, Mint>,
    #[account(mut)]
    pub source: InterfaceAccount<'info, TokenAccount>,
    #[account(mut)]
    pub destination: InterfaceAccount<'info, TokenAccount>,
    pub token_program: Interface<'info, TokenInterface>,
    pub system_program: Program<'info, System>,
}

pub fn handle_execute_payment(
    ctx: Context<ExecutePayment>,
    payment_id: [u8; 16],
    merchant: Pubkey,
    amount: u64,
    expires_at: i64,
) -> Result<()> {
    let accounts = &ctx.accounts;
    let owner = accounts.owner.key();
    let agent = accounts.agent.key();

    verify_registration(&accounts.registration, &owner, &agent)?;

    require!(amount > 0, ErrorCode::ZeroAmount);
    require!(
        Clock::get()?.unix_timestamp < expires_at,
        ErrorCode::PaymentExpired
    );

    require_keys_eq!(accounts.mint.key(), TEST_MINT, ErrorCode::UnsupportedMint);
    require_keys_eq!(accounts.source.mint, TEST_MINT, ErrorCode::UnsupportedMint);
    require_keys_eq!(
        accounts.destination.mint,
        TEST_MINT,
        ErrorCode::UnsupportedMint
    );

    require_keys_eq!(accounts.source.owner, owner, ErrorCode::WrongSourceOwner);
    require_keys_neq!(merchant, owner, ErrorCode::SelfPayment);
    require_keys_eq!(
        accounts.destination.owner,
        merchant,
        ErrorCode::WrongDestinationOwner
    );
    require!(
        accounts.source.amount >= amount,
        ErrorCode::InsufficientSourceBalance
    );

    let receipt = accounts.receipt.to_account_info();
    require!(
        !is_initialized_by_program(&receipt),
        ErrorCode::PaymentAlreadyCompleted
    );

    let bump = ctx.bumps.receipt;
    let space = PaymentReceipt::DISCRIMINATOR.len() + PaymentReceipt::INIT_SPACE;
    create_pda(
        &accounts.owner.to_account_info(),
        &receipt,
        space,
        &[RECEIPT_SEED, owner.as_ref(), payment_id.as_ref(), &[bump]],
    )?;
    write_account(
        &receipt,
        &PaymentReceipt {
            owner,
            agent,
            merchant,
            mint: accounts.mint.key(),
            source: accounts.source.key(),
            destination: accounts.destination.key(),
            payment_id,
            amount,
            expires_at,
            bump,
        },
    )?;

    transfer_checked(
        CpiContext::new(
            accounts.token_program.key(),
            TransferChecked {
                from: accounts.source.to_account_info(),
                mint: accounts.mint.to_account_info(),
                to: accounts.destination.to_account_info(),
                authority: accounts.owner.to_account_info(),
            },
        ),
        amount,
        accounts.mint.decimals,
    )?;

    emit!(PaymentExecuted {
        owner,
        agent,
        merchant,
        mint: accounts.mint.key(),
        receipt: receipt.key(),
        payment_id,
        amount,
    });
    Ok(())
}

/// The canonical registration for `owner` and `agent` must exist, be owned by
/// this program and name both signers (REQ-07).
fn verify_registration(registration: &AccountInfo, owner: &Pubkey, agent: &Pubkey) -> Result<()> {
    require!(
        is_initialized_by_program(registration),
        ErrorCode::AgentNotRegistered
    );

    let data = registration.try_borrow_data()?;
    let record = AgentRegistration::try_deserialize(&mut &data[..])
        .map_err(|_| error!(ErrorCode::AgentNotRegistered))?;
    require!(
        record.owner == *owner && record.agent == *agent,
        ErrorCode::AgentNotRegistered
    );

    let canonical = Pubkey::create_program_address(
        &[AGENT_SEED, owner.as_ref(), agent.as_ref(), &[record.bump]],
        &crate::ID,
    )
    .map_err(|_| error!(ErrorCode::AgentNotRegistered))?;
    require_keys_eq!(registration.key(), canonical, ErrorCode::AgentNotRegistered);
    Ok(())
}
