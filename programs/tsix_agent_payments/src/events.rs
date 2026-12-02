use anchor_lang::prelude::*;

#[event]
pub struct AgentRegistered {
    pub owner: Pubkey,
    pub agent: Pubkey,
    pub registration: Pubkey,
}

#[event]
pub struct PaymentExecuted {
    pub owner: Pubkey,
    pub agent: Pubkey,
    pub merchant: Pubkey,
    pub mint: Pubkey,
    pub receipt: Pubkey,
    pub payment_id: [u8; 16],
    /// Base units of `mint`.
    pub amount: u64,
}
