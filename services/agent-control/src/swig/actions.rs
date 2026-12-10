//! Swig permission actions.
//!
//! An action is an eight-byte header followed by a payload:
//! `permission: u16`, `length: u16`, `boundary: u32`, payload. The boundary is
//! the offset just past the action in the full actions buffer.

use super::Pubkey;

const ACTION_HEADER_LEN: usize = 8;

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

    pub fn count(&self) -> u8 {
        debug_assert!(self.actions.len() <= usize::from(u8::MAX));
        self.actions.len() as u8
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut data = Vec::new();
        let mut cursor = 0usize;
        for action in &self.actions {
            let payload = action.encode_payload();
            let boundary = cursor + ACTION_HEADER_LEN + payload.len();
            data.extend_from_slice(&action.permission().to_le_bytes());
            data.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            data.extend_from_slice(&(boundary as u32).to_le_bytes());
            data.extend_from_slice(&payload);
            cursor = boundary;
        }
        data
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
        let encoded = Actions::new().all().encode();
        assert_eq!(encoded, vec![7, 0, 0, 0, 8, 0, 0, 0]);
    }

    #[test]
    fn token_limit_matches_reference_bytes() {
        let encoded = Actions::new()
            .token_limit(key(WRAPPED_SOL), 100_000_000)
            .program(key(TOKEN_PROGRAM))
            .encode();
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
            .encode();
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
            .encode();
        let expected = hex(
            "1200480050000000069b8857feab8184fb687f634618c035dac439dc1aeb3b5598a0f00000000001\
             06ddf6e1d765a193d9cbe146ceeb79ac1cb485ed5f5b37913a8cf5857eff00a9\
             00e1f50500000000",
        );
        assert_eq!(encoded, expected);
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
