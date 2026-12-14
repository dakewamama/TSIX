use anchor_lang::prelude::*;

/// Singleton at `["config"]`, initialized by this program's upgrade authority.
#[account]
#[derive(InitSpace)]
pub struct PayConfig {
    pub mint: Pubkey,
    pub treasury: Pubkey,
    pub treasury_owner: Pubkey,
    pub fee_bps: u16,
    pub bump: u8,
}

/// Registered settlement terms at `["merchant", authority]`.
#[account]
#[derive(InitSpace)]
pub struct Merchant {
    pub authority: Pubkey,
    pub destination: Pubkey,
    pub bump: u8,
}

/// Permanent settlement record at `["intent", merchant, intent_id]`.
#[account]
#[derive(InitSpace)]
pub struct PaymentIntent {
    pub merchant: Pubkey,
    pub intent_id: [u8; 16],
    pub mint: Pubkey,
    pub destination: Pubkey,
    pub treasury: Pubkey,
    pub gross: u64,
    pub fee: u64,
    pub expires_at: i64,
    pub reference: Pubkey,
    pub status: IntentStatus,
    pub bump: u8,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Eq, PartialEq, InitSpace)]
pub enum IntentStatus {
    Open,
    Paid,
    Cancelled,
}

#[event]
pub struct IntentPaid {
    pub intent: Pubkey,
    pub merchant: Pubkey,
    pub payer: Pubkey,
    pub mint: Pubkey,
    pub reference: Pubkey,
    pub merchant_amount: u64,
    pub treasury_amount: u64,
}
