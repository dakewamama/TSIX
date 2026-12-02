use anchor_lang::prelude::*;

/// Agent registered for an organization owner.
///
/// PDA seeds: `["agent", owner, agent]`. Created by IX-01, read by IX-02.
/// No update or close instruction exists for this account.
#[account]
#[derive(InitSpace)]
pub struct AgentRegistration {
    pub owner: Pubkey,
    pub agent: Pubkey,
    pub bump: u8,
}

/// Record of a completed payment and its signed terms.
///
/// PDA seeds: `["receipt", owner, payment_id]`. Created by IX-02 in the same
/// transaction as the transfer. No update or close instruction exists.
#[account]
#[derive(InitSpace)]
pub struct PaymentReceipt {
    pub owner: Pubkey,
    pub agent: Pubkey,
    pub merchant: Pubkey,
    pub mint: Pubkey,
    pub source: Pubkey,
    pub destination: Pubkey,
    pub payment_id: [u8; 16],
    /// Base units of `mint`.
    pub amount: u64,
    /// Unix seconds.
    pub expires_at: i64,
    pub bump: u8,
}
