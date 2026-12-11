#![forbid(unsafe_code)]

//! Pure deterministic Rust accounting kernel for the Shared Stablecoin Spending
//! Authority protocol. Mirrors `docs/formal/spending_authority/SpendingAuthority/`
//! 1:1 with zero Solana or Anchor dependencies and checked u64 arithmetic only.

pub mod errors;
pub mod solana_adapter;
pub mod state;
pub mod transitions;

pub use errors::Error;
pub use state::{
    checked_add, checked_sub, Grant, GrantKey, InvariantViolation, PaymentId, PaymentReceipt,
    Policy, PolicyId, PolicyKey, Pubkey, ReceiptKey, Session, SessionId, SessionKey, SessionStatus,
    Timestamp, TokenProgram, WorldState, POLICY_VERSION,
};
pub use transitions::{
    close_session, deposit, direct_pay, exec_trace, grant_agent, initialize_policy,
    reserve_session, revoke_agent, settle_session, step, stray_deposit, withdraw_unreserved,
    Instruction,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn pk(tag: u8) -> Pubkey {
        let mut out = [0u8; 32];
        out[0] = tag;
        out
    }

    #[test]
    fn witness_trace_matches_lean_non_vacuity_proof() {
        let owner = pk(1);
        let mint = pk(100);
        let vault = pk(200);
        let agent1 = pk(10);
        let recip1 = pk(201);
        let agent2 = pk(20);
        let recip2 = pk(202);
        let bystander = pk(99);

        let trace = [
            Instruction::InitializePolicy {
                owner,
                policy_id: 42,
                mint,
                vault,
                lifetime_limit: 1000,
                token_program: TokenProgram::LegacySpl,
                bump: 254,
            },
            Instruction::Deposit {
                caller: owner,
                mint,
                amount: 700,
                token_program: TokenProgram::LegacySpl,
            },
            Instruction::GrantAgent {
                caller: owner,
                agent: agent1,
                recipient_token_account: recip1,
                recipient_mint: mint,
                token_program: TokenProgram::LegacySpl,
                grant_limit: 600,
                bump: 253,
            },
            Instruction::DirectPay {
                caller: agent1,
                agent: agent1,
                payment_id: 1,
                mint,
                recipient_token_account: recip1,
                amount: 150,
                token_program: TokenProgram::LegacySpl,
                receipt_bump: 251,
            },
            Instruction::ReserveSession {
                caller: agent1,
                agent: agent1,
                session_id: 101,
                maximum: 250,
                expires_at: 200,
                now: 100,
                session_bump: 250,
            },
            Instruction::RevokeAgent {
                caller: owner,
                agent: agent1,
            },
            Instruction::SettleSession {
                caller: agent1,
                agent: agent1,
                session_id: 101,
                mint,
                recipient_token_account: recip1,
                amount: 180,
                now: 199,
                token_program: TokenProgram::LegacySpl,
            },
            Instruction::GrantAgent {
                caller: owner,
                agent: agent2,
                recipient_token_account: recip2,
                recipient_mint: mint,
                token_program: TokenProgram::LegacySpl,
                grant_limit: 500,
                bump: 252,
            },
            Instruction::ReserveSession {
                caller: agent2,
                agent: agent2,
                session_id: 201,
                maximum: 300,
                expires_at: 300,
                now: 200,
                session_bump: 249,
            },
            Instruction::CloseSession {
                caller: bystander,
                agent: agent2,
                session_id: 201,
                now: 300,
            },
            Instruction::StrayDeposit { amount: 130 },
            Instruction::WithdrawUnreserved {
                caller: owner,
                mint,
                amount: 200,
                token_program: TokenProgram::LegacySpl,
            },
        ];

        let mut state = WorldState::empty();
        assert_eq!(state.check_well_formed(), Ok(()));
        for ix in &trace {
            state = step(&state, ix).expect("witness step must succeed");
            assert_eq!(state.check_well_formed(), Ok(()));
        }

        let policy = state.policy.as_ref().expect("policy initialized");
        assert_eq!(state.vault_balance, 300);
        assert_eq!(policy.lifetime_limit, 1000);
        assert_eq!(policy.spent, 330);
        assert_eq!(policy.reserved, 0);
        assert_eq!(state.grants.len(), 2);
        assert_eq!(state.sessions.len(), 2);
        assert_eq!(state.receipts.len(), 1);
    }
}
