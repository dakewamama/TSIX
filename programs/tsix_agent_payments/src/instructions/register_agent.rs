use anchor_lang::prelude::*;

use crate::error::ErrorCode;

/// IX-01 accounts. Registration creation, seeds and refusals land in CP-03.
#[derive(Accounts)]
#[instruction(agent: Pubkey)]
pub struct RegisterAgent<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    /// CHECK: AgentRegistration PDA `["agent", owner, agent]`, created in CP-03.
    #[account(mut)]
    pub registration: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

pub fn handle_register_agent(_ctx: Context<RegisterAgent>, _agent: Pubkey) -> Result<()> {
    err!(ErrorCode::NotImplemented)
}
