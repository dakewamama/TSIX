//! Minimal Swig wire types for on-chain spending enforcement (AC-03).
//!
//! The instruction layouts match the deployed Swig program `3.0.0`
//! (`swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB`) as encoded by
//! `@swig-wallet/coder 3.0.0` and `@swig-wallet/kit 3.0.0` (Apache-2.0). No
//! AGPL crate is linked.

mod actions;
mod instruction;
mod pda;
mod pubkey;

pub use actions::{Action, Actions, EncodeError};
pub use instruction::{
    add_authority_v1, create_session_v1, create_v1, decode_sign_v2, remove_authority_v1, sign_v2,
    AccountMeta, CompactInstruction, Instruction, SignV2, SignV2DecodeError,
};
pub use pda::{find_program_address, find_swig_pda, find_swig_wallet_address, PdaError};
pub use pubkey::{Pubkey, PubkeyError};

/// Deployed Swig program, devnet and mainnet.
pub const SWIG_PROGRAM_ID: Pubkey = Pubkey::from_bytes([
    0x0d, 0x0c, 0xe9, 0x42, 0xe1, 0xe7, 0xc5, 0x06, 0xe2, 0x18, 0xdf, 0x0d, 0x7d, 0xf1, 0xc5, 0x2f,
    0xaf, 0xdc, 0x35, 0x29, 0xe4, 0x8d, 0x67, 0x4d, 0x1d, 0xb2, 0x4c, 0x75, 0xb5, 0x4c, 0xcc, 0xbe,
]);

/// System program, used by wallet creation and authority management.
pub const SYSTEM_PROGRAM_ID: Pubkey = Pubkey::from_bytes([0u8; 32]);
