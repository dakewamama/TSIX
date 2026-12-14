//! Base58 public keys without pulling in the Solana SDK.

use std::{fmt, str::FromStr};

/// A 32-byte Solana public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Pubkey([u8; 32]);

impl Pubkey {
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub const fn to_bytes(self) -> [u8; 32] {
        self.0
    }

    pub fn from_base58(text: &str) -> Result<Self, PubkeyError> {
        let mut bytes = [0u8; 32];
        let len = bs58::decode(text)
            .onto(&mut bytes)
            .map_err(|_| PubkeyError)?;
        if len == bytes.len() {
            Ok(Self(bytes))
        } else {
            Err(PubkeyError)
        }
    }

    pub fn to_base58(self) -> String {
        bs58::encode(self.0).into_string()
    }
}

impl fmt::Display for Pubkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_base58())
    }
}

impl fmt::Debug for Pubkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Pubkey").field(&self.to_base58()).finish()
    }
}

impl FromStr for Pubkey {
    type Err = PubkeyError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::from_base58(text)
    }
}

/// A value that is not a valid base58-encoded 32-byte public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PubkeyError;

impl fmt::Display for PubkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a base58-encoded 32-byte public key")
    }
}

impl std::error::Error for PubkeyError {}

#[cfg(test)]
mod tests {
    use super::*;

    const SWIG: &str = "swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB";

    #[test]
    fn base58_round_trip() {
        let key = Pubkey::from_base58(SWIG).expect("valid base58");
        assert_eq!(key.to_base58(), SWIG);
    }

    #[test]
    fn rejects_wrong_length_and_characters() {
        assert_eq!(Pubkey::from_base58("1111"), Err(PubkeyError));
        assert_eq!(Pubkey::from_base58("0OIl"), Err(PubkeyError));
    }
}
