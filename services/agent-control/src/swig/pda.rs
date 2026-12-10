//! Program-derived addresses for Swig wallets.

use std::fmt;

use sha2::{Digest, Sha256};

use super::{Pubkey, SWIG_PROGRAM_ID};

const PROGRAM_DERIVED_ADDRESS_MARKER: &[u8] = b"ProgramDerivedAddress";
const SWIG_SEED: &[u8] = b"swig";
const SWIG_WALLET_SEED: &[u8] = b"swig-wallet-address";

/// No bump in `0..=255` produced an off-curve address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdaError;

impl fmt::Display for PdaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no off-curve program address for the given seeds")
    }
}

impl std::error::Error for PdaError {}

/// Finds the first off-curve address for `seeds` under `program_id`.
pub fn find_program_address(
    seeds: &[&[u8]],
    program_id: &Pubkey,
) -> Result<(Pubkey, u8), PdaError> {
    for bump in (0..=u8::MAX).rev() {
        let mut hasher = Sha256::new();
        for seed in seeds {
            hasher.update(seed);
        }
        hasher.update([bump]);
        hasher.update(program_id.to_bytes());
        hasher.update(PROGRAM_DERIVED_ADDRESS_MARKER);

        let address: [u8; 32] = hasher.finalize().into();
        if !is_on_curve(&address) {
            return Ok((Pubkey::from_bytes(address), bump));
        }
    }
    Err(PdaError)
}

/// The Swig account address for a wallet id.
pub fn find_swig_pda(id: &[u8; 32]) -> Result<(Pubkey, u8), PdaError> {
    find_program_address(&[SWIG_SEED, id], &SWIG_PROGRAM_ID)
}

/// The Swig wallet address (the account that owns assets) for a Swig account.
pub fn find_swig_wallet_address(swig: &Pubkey) -> Result<(Pubkey, u8), PdaError> {
    find_program_address(&[SWIG_WALLET_SEED, &swig.to_bytes()], &SWIG_PROGRAM_ID)
}

fn is_on_curve(bytes: &[u8; 32]) -> bool {
    ed25519_dalek::VerifyingKey::from_bytes(bytes).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> Pubkey {
        Pubkey::from_base58(text).expect("valid base58")
    }

    #[test]
    fn swig_pda_matches_reference_fixture() {
        let id = [9u8; 32];
        let (address, bump) = find_swig_pda(&id).expect("pda");
        assert_eq!(
            address.to_base58(),
            "2W8pm3JijgRgHVvMUoDnRsaus3Mu4SyBJQRLpmQq2XPJ"
        );
        assert_eq!(bump, 254);
    }

    #[test]
    fn wallet_address_matches_reference_fixture() {
        let swig = key("2W8pm3JijgRgHVvMUoDnRsaus3Mu4SyBJQRLpmQq2XPJ");
        let (address, bump) = find_swig_wallet_address(&swig).expect("pda");
        assert_eq!(
            address.to_base58(),
            "BYHQ6FwhrCARe7zgXnn8VBC6xEEzX94tuQpBcuhjeNSq"
        );
        assert_eq!(bump, 255);
    }

    #[test]
    fn deployed_wallet_address_matches_devnet_account() {
        let swig = key("2R9dXnRnnmhv56EFQoQ2W8tT7TD3NbatexdKsVePeqfM");
        let (address, _) = find_swig_wallet_address(&swig).expect("pda");
        assert_eq!(
            address.to_base58(),
            "61XWFyNjK2vYPMh9TkJd5zU6r9nnSiAEXMK4nWPfR77f"
        );
    }
}
