//! Swig permission actions.
//!
//! An action is an eight-byte header followed by a payload:
//! `permission: u16`, `length: u16`, `boundary: u32`, payload. The boundary is
//! the offset just past the action in the full actions buffer.

use std::fmt;

use super::{PdaError, Pubkey};

const ACTION_HEADER_LEN: usize = 8;

/// A value does not fit the width of its field in the Swig wire format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodeError {
    /// More actions than a `u8` count can hold.
    TooManyActions { count: usize },
    /// The encoded actions do not fit their `u16` length or `u32` boundary.
    ActionsTooLong { len: usize },
    /// More inner instructions than a `u8` count can hold.
    TooManyInstructions { count: usize },
    /// An inner instruction has more accounts than a `u8` count can hold.
    TooManyInnerAccounts { count: usize },
    /// An outer account index does not fit a `u8`.
    AccountIndexOutOfRange { index: usize },
    /// Inner instruction data does not fit its `u16` length.
    InstructionDataTooLong { len: usize },
    /// The compact instruction payload does not fit its `u16` length.
    PayloadTooLong { len: usize },
    /// A program address could not be derived.
    Pda(PdaError),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyActions { count } => write!(f, "{count} actions exceed 255"),
            Self::ActionsTooLong { len } => {
                write!(f, "encoded actions of {len} bytes are too long")
            }
            Self::TooManyInstructions { count } => {
                write!(f, "{count} inner instructions exceed 255")
            }
            Self::TooManyInnerAccounts { count } => {
                write!(f, "{count} accounts in one inner instruction exceed 255")
            }
            Self::AccountIndexOutOfRange { index } => {
                write!(f, "account index {index} exceeds 255")
            }
            Self::InstructionDataTooLong { len } => {
                write!(f, "inner instruction data of {len} bytes exceeds 65535")
            }
            Self::PayloadTooLong { len } => {
                write!(
                    f,
                    "compact instruction payload of {len} bytes exceeds 65535"
                )
            }
            Self::Pda(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for EncodeError {}

impl From<PdaError> for EncodeError {
    fn from(err: PdaError) -> Self {
        Self::Pda(err)
    }
}

const PERMISSION_PROGRAM: u16 = 3;
const PERMISSION_TOKEN_LIMIT: u16 = 5;
const PERMISSION_TOKEN_RECURRING_LIMIT: u16 = 6;
const PERMISSION_ALL: u16 = 7;
const PERMISSION_TOKEN_DESTINATION_LIMIT: u16 = 18;

/// One permission granted to a Swig role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// All permissions, including managing authorities.
    All,
    /// Allow calls to a program.
    Program { program_id: Pubkey },
    /// Cap total spending of one mint.
    TokenLimit { mint: Pubkey, amount: u64 },
    /// Cap spending of one mint per slot window.
    TokenRecurringLimit {
        mint: Pubkey,
        window: u64,
        recurring_amount: u64,
    },
    /// Cap spending of one mint to one destination token account.
    TokenDestinationLimit {
        mint: Pubkey,
        destination: Pubkey,
        amount: u64,
    },
}

impl Action {
    fn permission(self) -> u16 {
        match self {
            Self::All => PERMISSION_ALL,
            Self::Program { .. } => PERMISSION_PROGRAM,
            Self::TokenLimit { .. } => PERMISSION_TOKEN_LIMIT,
            Self::TokenRecurringLimit { .. } => PERMISSION_TOKEN_RECURRING_LIMIT,
            Self::TokenDestinationLimit { .. } => PERMISSION_TOKEN_DESTINATION_LIMIT,
        }
    }

    fn payload_len(self) -> usize {
        match self {
            Self::All => 0,
            Self::Program { .. } => 32,
            Self::TokenLimit { .. } => 40,
            Self::TokenRecurringLimit { .. } => 64,
            Self::TokenDestinationLimit { .. } => 72,
        }
    }

    fn encode_payload(self) -> Vec<u8> {
        let mut data = Vec::with_capacity(self.payload_len());
        match self {
            Self::All => {}
            Self::Program { program_id } => data.extend_from_slice(&program_id.to_bytes()),
            Self::TokenLimit { mint, amount } => {
                data.extend_from_slice(&mint.to_bytes());
                data.extend_from_slice(&amount.to_le_bytes());
            }
            Self::TokenRecurringLimit {
                mint,
                window,
                recurring_amount,
            } => {
                // The reference builder seeds the current amount with the
                // recurring amount and the reset slot with zero.
                data.extend_from_slice(&mint.to_bytes());
                data.extend_from_slice(&window.to_le_bytes());
                data.extend_from_slice(&recurring_amount.to_le_bytes());
                data.extend_from_slice(&recurring_amount.to_le_bytes());
                data.extend_from_slice(&0u64.to_le_bytes());
            }
            Self::TokenDestinationLimit {
                mint,
                destination,
                amount,
            } => {
                data.extend_from_slice(&mint.to_bytes());
                data.extend_from_slice(&destination.to_bytes());
                data.extend_from_slice(&amount.to_le_bytes());
            }
        }
        data
    }
}

/// An ordered set of permissions for a role.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Actions {
    actions: Vec<Action>,
}

impl Actions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn all(mut self) -> Self {
        self.actions.push(Action::All);
        self
    }

    pub fn program(mut self, program_id: Pubkey) -> Self {
        self.actions.push(Action::Program { program_id });
        self
    }

    pub fn token_limit(mut self, mint: Pubkey, amount: u64) -> Self {
        self.actions.push(Action::TokenLimit { mint, amount });
        self
    }

    pub fn token_recurring_limit(
        mut self,
        mint: Pubkey,
        window: u64,
        recurring_amount: u64,
    ) -> Self {
        self.actions.push(Action::TokenRecurringLimit {
            mint,
            window,
            recurring_amount,
        });
        self
    }

    pub fn token_destination_limit(
        mut self,
        mint: Pubkey,
        destination: Pubkey,
        amount: u64,
    ) -> Self {
        self.actions.push(Action::TokenDestinationLimit {
            mint,
            destination,
            amount,
        });
        self
    }

    pub fn count(&self) -> Result<u8, EncodeError> {
        u8::try_from(self.actions.len()).map_err(|_| EncodeError::TooManyActions {
            count: self.actions.len(),
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut data = Vec::new();
        let mut cursor = 0usize;
        for action in &self.actions {
            let payload = action.encode_payload();
            let boundary = cursor + ACTION_HEADER_LEN + payload.len();
            let payload_len = u16::try_from(payload.len())
                .map_err(|_| EncodeError::ActionsTooLong { len: boundary })?;
            let boundary_field = u32::try_from(boundary)
                .map_err(|_| EncodeError::ActionsTooLong { len: boundary })?;
            data.extend_from_slice(&action.permission().to_le_bytes());
            data.extend_from_slice(&payload_len.to_le_bytes());
            data.extend_from_slice(&boundary_field.to_le_bytes());
            data.extend_from_slice(&payload);
            cursor = boundary;
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> Pubkey {
        Pubkey::from_base58(text).expect("valid base58")
    }

    const WRAPPED_SOL: &str = "So11111111111111111111111111111111111111112";
    const TOKEN_PROGRAM: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

    #[test]
    fn all_is_a_single_zero_length_action() {
        let encoded = Actions::new().all().encode().expect("encode");
        assert_eq!(encoded, vec![7, 0, 0, 0, 8, 0, 0, 0]);
    }

    #[test]
    fn token_limit_matches_reference_bytes() {
        let encoded = Actions::new()
            .token_limit(key(WRAPPED_SOL), 100_000_000)
            .program(key(TOKEN_PROGRAM))
            .encode()
            .expect("encode");
        let expected = hex(
            "0500280030000000069b8857feab8184fb687f634618c035dac439dc1aeb3b5598a0f0000000000100e1f50500000000\
             030020005800000006ddf6e1d765a193d9cbe146ceeb79ac1cb485ed5f5b37913a8cf5857eff00a9",
        );
        assert_eq!(encoded, expected);
    }

    #[test]
    fn recurring_limit_seeds_current_amount() {
        let encoded = Actions::new()
            .token_recurring_limit(key(WRAPPED_SOL), 8, 50_000_000)
            .encode()
            .expect("encode");
        let expected = hex(
            "0600400048000000069b8857feab8184fb687f634618c035dac439dc1aeb3b5598a0f00000000001\
             080000000000000080f0fa020000000080f0fa02000000000000000000000000",
        );
        assert_eq!(encoded, expected);
    }

    #[test]
    fn destination_limit_matches_reference_bytes() {
        let encoded = Actions::new()
            .token_destination_limit(key(WRAPPED_SOL), key(TOKEN_PROGRAM), 100_000_000)
            .encode()
            .expect("encode");
        let expected = hex(
            "1200480050000000069b8857feab8184fb687f634618c035dac439dc1aeb3b5598a0f00000000001\
             06ddf6e1d765a193d9cbe146ceeb79ac1cb485ed5f5b37913a8cf5857eff00a9\
             00e1f50500000000",
        );
        assert_eq!(encoded, expected);
    }

    #[test]
    fn count_rejects_more_than_255_actions() {
        let actions = (0..256).fold(Actions::new(), |actions, _| actions.all());
        assert_eq!(
            actions.count(),
            Err(EncodeError::TooManyActions { count: 256 })
        );
        assert_eq!(
            (0..255)
                .fold(Actions::new(), |actions, _| actions.all())
                .count(),
            Ok(255)
        );
    }

    fn hex(text: &str) -> Vec<u8> {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        compact
            .as_bytes()
            .chunks(2)
            .map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).expect("ascii"), 16).expect("hex")
            })
            .collect()
    }
}
