pub mod constants;
pub mod error;
pub mod events;
pub mod instructions;
pub mod state;
pub mod utils;

use anchor_lang::prelude::*;

pub use constants::*;
pub use instructions::*;
pub use state::*;

declare_id!("8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN");

#[program]
pub mod tsix_agent_payments {
    use super::*;

    /// IX-01. Implements REQ-01 to REQ-04.
    pub fn register_agent(ctx: Context<RegisterAgent>, agent: Pubkey) -> Result<()> {
        crate::instructions::register_agent::handle_register_agent(ctx, agent)
    }

    /// IX-02. Implements REQ-05 to REQ-18.
    pub fn execute_payment(
        ctx: Context<ExecutePayment>,
        payment_id: [u8; 16],
        merchant: Pubkey,
        amount: u64,
        expires_at: i64,
    ) -> Result<()> {
        crate::instructions::execute_payment::handle_execute_payment(
            ctx, payment_id, merchant, amount, expires_at,
        )
    }
}
