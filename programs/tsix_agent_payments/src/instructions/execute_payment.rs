use anchor_lang::prelude::*;
use anchor_spl::token_interface::{Mint, TokenAccount, TokenInterface};

use crate::error::ErrorCode;

/// IX-02 accounts. Validation lands in CP-04 and CP-05, transfer and receipt in CP-06.
#[derive(Accounts)]
#[instruction(payment_id: [u8; 16])]
pub struct ExecutePayment<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    pub agent: Signer<'info>,
    /// CHECK: AgentRegistration PDA `["agent", owner, agent]`, validated in CP-04.
    pub registration: UncheckedAccount<'info>,
    /// CHECK: PaymentReceipt PDA `["receipt", owner, payment_id]`, created in CP-06.
    #[account(mut)]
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
    _ctx: Context<ExecutePayment>,
    _payment_id: [u8; 16],
    _merchant: Pubkey,
    _amount: u64,
    _expires_at: i64,
) -> Result<()> {
    err!(ErrorCode::NotImplemented)
}
