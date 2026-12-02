use anchor_lang::{prelude::*, Discriminator};

use crate::{
    constants::AGENT_SEED,
    error::ErrorCode,
    events::AgentRegistered,
    state::AgentRegistration,
    utils::{create_pda, is_initialized_by_program, write_account},
};

/// IX-01 accounts.
#[derive(Accounts)]
#[instruction(agent: Pubkey)]
pub struct RegisterAgent<'info> {
    /// CHECK: Organization owner. Must sign (REQ-01) and pays rent.
    #[account(mut, signer @ ProgramError::MissingRequiredSignature)]
    pub owner: UncheckedAccount<'info>,
    /// CHECK: AgentRegistration PDA `["agent", owner, agent]`, created by this instruction.
    #[account(mut, seeds = [AGENT_SEED, owner.key().as_ref(), agent.as_ref()], bump)]
    pub registration: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

pub fn handle_register_agent(ctx: Context<RegisterAgent>, agent: Pubkey) -> Result<()> {
    let owner = ctx.accounts.owner.key();
    require_keys_neq!(agent, owner, ErrorCode::OwnerCannotBeAgent);

    let registration = ctx.accounts.registration.to_account_info();
    require!(
        !is_initialized_by_program(&registration),
        ErrorCode::AgentAlreadyRegistered
    );

    let bump = ctx.bumps.registration;
    let space = AgentRegistration::DISCRIMINATOR.len() + AgentRegistration::INIT_SPACE;
    create_pda(
        &ctx.accounts.owner.to_account_info(),
        &registration,
        space,
        &[AGENT_SEED, owner.as_ref(), agent.as_ref(), &[bump]],
    )?;
    write_account(&registration, &AgentRegistration { owner, agent, bump })?;

    emit!(AgentRegistered {
        owner,
        agent,
        registration: registration.key()
    });
    Ok(())
}
