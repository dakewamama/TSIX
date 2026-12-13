use core::fmt;

/// Named error taxonomy mirroring SpendingAuthority/Errors.lean 1:1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Error {
    PolicyAlreadyInitialized,
    PolicyNotInitialized,
    InvalidInitialState,
    UnsupportedTokenProgram,
    InvalidMint,
    InvalidLimit,
    InvalidAmount,
    InvalidBump,
    InvalidIdentifier,
    Unauthorized,
    InvalidRecipient,
    GrantAlreadyExists,
    GrantNotFound,
    GrantInactive,
    PaymentIdAlreadyUsed,
    SessionIdAlreadyUsed,
    SessionNotFound,
    SessionNotOpen,
    InvalidExpiry,
    SessionExpired,
    ExceedsSessionMaximum,
    OrgLimitExceeded,
    GrantLimitExceeded,
    InsufficientUnreservedLiquidity,
    ArithmeticOverflow,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::PolicyAlreadyInitialized => "PolicyAlreadyInitialized",
            Self::PolicyNotInitialized => "PolicyNotInitialized",
            Self::InvalidInitialState => "InvalidInitialState",
            Self::UnsupportedTokenProgram => "UnsupportedTokenProgram",
            Self::InvalidMint => "InvalidMint",
            Self::InvalidLimit => "InvalidLimit",
            Self::InvalidAmount => "InvalidAmount",
            Self::InvalidBump => "InvalidBump",
            Self::InvalidIdentifier => "InvalidIdentifier",
            Self::Unauthorized => "Unauthorized",
            Self::InvalidRecipient => "InvalidRecipient",
            Self::GrantAlreadyExists => "GrantAlreadyExists",
            Self::GrantNotFound => "GrantNotFound",
            Self::GrantInactive => "GrantInactive",
            Self::PaymentIdAlreadyUsed => "PaymentIdAlreadyUsed",
            Self::SessionIdAlreadyUsed => "SessionIdAlreadyUsed",
            Self::SessionNotFound => "SessionNotFound",
            Self::SessionNotOpen => "SessionNotOpen",
            Self::InvalidExpiry => "InvalidExpiry",
            Self::SessionExpired => "SessionExpired",
            Self::ExceedsSessionMaximum => "ExceedsSessionMaximum",
            Self::OrgLimitExceeded => "OrgLimitExceeded",
            Self::GrantLimitExceeded => "GrantLimitExceeded",
            Self::InsufficientUnreservedLiquidity => "InsufficientUnreservedLiquidity",
            Self::ArithmeticOverflow => "ArithmeticOverflow",
        };
        f.write_str(name)
    }
}

impl std::error::Error for Error {}
