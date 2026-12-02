use anchor_lang::prelude::*;

#[error_code]
pub enum ErrorCode {
    #[msg("The owner cannot register itself as its agent")]
    OwnerCannotBeAgent,
    #[msg("The agent is already registered for this owner")]
    AgentAlreadyRegistered,
    #[msg("The agent is not registered for the signing owner")]
    AgentNotRegistered,
    #[msg("The payment amount must be greater than zero")]
    ZeroAmount,
    #[msg("The payment is at or past its expiry")]
    PaymentExpired,
    #[msg("This payment ID has already been completed for the owner")]
    PaymentAlreadyCompleted,
    #[msg("The mint is not the configured test mint")]
    UnsupportedMint,
    #[msg("The source token account is not owned by the signing owner")]
    WrongSourceOwner,
    #[msg("The destination token account is not owned by the merchant")]
    WrongDestinationOwner,
    #[msg("The owner cannot pay itself as the merchant")]
    SelfPayment,
    #[msg("The source balance is below the signed amount")]
    InsufficientSourceBalance,
    #[msg("Instruction not implemented yet")]
    NotImplemented,
}
