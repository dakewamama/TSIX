//! Swig instruction encoders.
//!
//! Only the instructions needed for agent spending enforcement are encoded:
//! wallet creation, authority management, session keys and signed execution.

use std::collections::HashMap;

use super::{
    actions::Actions, find_swig_pda, find_swig_wallet_address, PdaError, Pubkey, SWIG_PROGRAM_ID,
    SYSTEM_PROGRAM_ID,
};

const CREATE_V1: u16 = 0;
const ADD_AUTHORITY_V1: u16 = 1;
const REMOVE_AUTHORITY_V1: u16 = 2;
const CREATE_SESSION_V1: u16 = 5;
const SIGN_V2: u16 = 11;

const AUTHORITY_TYPE_ED25519: u16 = 1;
const ED25519_PUBLIC_KEY_LEN: u16 = 32;

/// An account required by an instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountMeta {
    pub pubkey: Pubkey,
    pub is_signer: bool,
    pub is_writable: bool,
}

impl AccountMeta {
    pub const fn readonly(pubkey: Pubkey) -> Self {
        Self {
            pubkey,
            is_signer: false,
            is_writable: false,
        }
    }

    pub const fn writable(pubkey: Pubkey) -> Self {
        Self {
            pubkey,
            is_signer: false,
            is_writable: true,
        }
    }

    pub const fn readonly_signer(pubkey: Pubkey) -> Self {
        Self {
            pubkey,
            is_signer: true,
            is_writable: false,
        }
    }

    pub const fn writable_signer(pubkey: Pubkey) -> Self {
        Self {
            pubkey,
            is_signer: true,
            is_writable: true,
        }
    }
}

/// A program instruction with resolved account metas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub program_id: Pubkey,
    pub accounts: Vec<AccountMeta>,
    pub data: Vec<u8>,
}

/// Creates a Swig wallet and its root role with every permission.
pub fn create_v1(payer: Pubkey, id: [u8; 32], authority: Pubkey) -> Result<Instruction, PdaError> {
    let (swig, bump) = find_swig_pda(&id)?;
    let (wallet, wallet_bump) = find_swig_wallet_address(&swig)?;
    let actions = Actions::new().all();

    let mut data = Vec::with_capacity(72 + actions.encode().len());
    data.extend_from_slice(&CREATE_V1.to_le_bytes());
    data.extend_from_slice(&AUTHORITY_TYPE_ED25519.to_le_bytes());
    data.extend_from_slice(&ED25519_PUBLIC_KEY_LEN.to_le_bytes());
    data.push(bump);
    data.push(wallet_bump);
    data.extend_from_slice(&id);
    data.extend_from_slice(&authority.to_bytes());
    data.extend_from_slice(&actions.encode());

    Ok(Instruction {
        program_id: SWIG_PROGRAM_ID,
        accounts: vec![
            AccountMeta::writable(swig),
            AccountMeta::writable_signer(payer),
            AccountMeta::writable(wallet),
            AccountMeta::readonly(SYSTEM_PROGRAM_ID),
        ],
        data,
    })
}

/// Adds an Ed25519 authority with the given permissions.
pub fn add_authority_v1(
    swig: Pubkey,
    payer: Pubkey,
    acting_authority: Pubkey,
    acting_role_id: u32,
    new_authority: Pubkey,
    actions: &Actions,
) -> Instruction {
    let encoded = actions.encode();

    let mut data = Vec::with_capacity(48 + encoded.len());
    data.extend_from_slice(&ADD_AUTHORITY_V1.to_le_bytes());
    data.extend_from_slice(&ED25519_PUBLIC_KEY_LEN.to_le_bytes());
    data.extend_from_slice(&(encoded.len() as u16).to_le_bytes());
    data.extend_from_slice(&AUTHORITY_TYPE_ED25519.to_le_bytes());
    data.push(actions.count());
    data.extend_from_slice(&[0u8; 3]);
    data.extend_from_slice(&acting_role_id.to_le_bytes());
    data.extend_from_slice(&new_authority.to_bytes());
    data.extend_from_slice(&encoded);
    data.push(AUTHORITY_INDEX_ADD);

    Instruction {
        program_id: SWIG_PROGRAM_ID,
        accounts: vec![
            AccountMeta::writable(swig),
            AccountMeta::writable_signer(payer),
            AccountMeta::readonly(SYSTEM_PROGRAM_ID),
            AccountMeta::readonly_signer(acting_authority),
        ],
        data,
    }
}

/// Removes an authority, taking effect on the next transaction.
pub fn remove_authority_v1(
    swig: Pubkey,
    payer: Pubkey,
    acting_authority: Pubkey,
    acting_role_id: u32,
    role_to_remove: u32,
) -> Instruction {
    let mut data = Vec::with_capacity(17);
    data.extend_from_slice(&REMOVE_AUTHORITY_V1.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&[0u8; 4]);
    data.extend_from_slice(&acting_role_id.to_le_bytes());
    data.extend_from_slice(&role_to_remove.to_le_bytes());
    data.push(AUTHORITY_INDEX_REMOVE);

    Instruction {
        program_id: SWIG_PROGRAM_ID,
        accounts: vec![
            AccountMeta::writable(swig),
            AccountMeta::writable_signer(payer),
            AccountMeta::readonly(SYSTEM_PROGRAM_ID),
            AccountMeta::readonly_signer(acting_authority),
        ],
        data,
    }
}

/// Creates a session key for an existing authority.
pub fn create_session_v1(
    swig: Pubkey,
    payer: Pubkey,
    acting_authority: Pubkey,
    role_id: u32,
    session_key: Pubkey,
    duration_slots: u64,
) -> Instruction {
    let mut data = Vec::with_capacity(48);
    data.extend_from_slice(&CREATE_SESSION_V1.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&role_id.to_le_bytes());
    data.extend_from_slice(&duration_slots.to_le_bytes());
    data.extend_from_slice(&session_key.to_bytes());
    data.push(AUTHORITY_INDEX_SESSION);

    Instruction {
        program_id: SWIG_PROGRAM_ID,
        accounts: vec![
            AccountMeta::writable(swig),
            AccountMeta::writable_signer(payer),
            AccountMeta::readonly_signer(acting_authority),
        ],
        data,
    }
}

/// Wraps inner instructions in a Swig `SignV2`, enforcing the role's actions.
pub fn sign_v2(
    swig: Pubkey,
    wallet: Pubkey,
    authority: Pubkey,
    role_id: u32,
    inner: &[Instruction],
) -> Instruction {
    let mut accounts = vec![
        AccountMeta::writable(swig),
        AccountMeta::writable(wallet),
        AccountMeta::readonly_signer(authority),
    ];
    let mut indices = HashMap::new();
    indices.insert(swig, 0usize);
    indices.insert(wallet, 1usize);
    indices.insert(authority, 2usize);

    debug_assert!(inner.len() <= usize::from(u8::MAX));
    let mut compact = Vec::new();
    compact.push(inner.len() as u8);

    for instruction in inner {
        let program_index = accounts.len();
        debug_assert!(program_index <= usize::from(u8::MAX));
        compact.push(program_index as u8);
        accounts.push(AccountMeta::readonly(instruction.program_id));

        debug_assert!(instruction.accounts.len() <= usize::from(u8::MAX));
        compact.push(instruction.accounts.len() as u8);
        for meta in &instruction.accounts {
            let index = match indices.get(&meta.pubkey).copied() {
                Some(index) => {
                    accounts[index].is_writable |= meta.is_writable;
                    accounts[index].is_signer |= meta.is_signer;
                    index
                }
                None => {
                    let index = accounts.len();
                    debug_assert!(index <= usize::from(u8::MAX));
                    accounts.push(*meta);
                    indices.insert(meta.pubkey, index);
                    index
                }
            };
            compact.push(index as u8);
        }

        compact.extend_from_slice(&(instruction.data.len() as u16).to_le_bytes());
        compact.extend_from_slice(&instruction.data);
    }

    debug_assert!(compact.len() <= usize::from(u16::MAX));
    let mut data = Vec::with_capacity(8 + compact.len() + 1);
    data.extend_from_slice(&SIGN_V2.to_le_bytes());
    data.extend_from_slice(&(compact.len() as u16).to_le_bytes());
    data.extend_from_slice(&role_id.to_le_bytes());
    data.extend_from_slice(&compact);
    data.push(AUTHORITY_INDEX_SIGN);

    Instruction {
        program_id: SWIG_PROGRAM_ID,
        accounts,
        data,
    }
}

// Account indices of the acting authority in each instruction's meta list.
const AUTHORITY_INDEX_ADD: u8 = 3;
const AUTHORITY_INDEX_REMOVE: u8 = 3;
const AUTHORITY_INDEX_SESSION: u8 = 2;
const AUTHORITY_INDEX_SIGN: u8 = 2;

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> Pubkey {
        Pubkey::from_base58(text).expect("valid base58")
    }

    const TOKEN_PROGRAM: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

    #[test]
    fn create_v1_derives_wallet_and_root_role() {
        let payer = key("He22apA5HwSjcguhdptPzLqinrg1FpN4KZ8NEKd9K99J");
        let instruction = create_v1(payer, [9u8; 32], payer).expect("pda");
        assert_eq!(instruction.program_id, SWIG_PROGRAM_ID);
        assert_eq!(instruction.accounts.len(), 4);
        assert_eq!(
            instruction.accounts[0].pubkey.to_base58(),
            "2W8pm3JijgRgHVvMUoDnRsaus3Mu4SyBJQRLpmQq2XPJ"
        );
        assert!(instruction.accounts[1].is_writable && instruction.accounts[1].is_signer);
        assert_eq!(
            instruction.accounts[2].pubkey.to_base58(),
            "BYHQ6FwhrCARe7zgXnn8VBC6xEEzX94tuQpBcuhjeNSq"
        );
        assert_eq!(instruction.accounts[3].pubkey, SYSTEM_PROGRAM_ID);
        assert_eq!(&instruction.data[..2], &CREATE_V1.to_le_bytes());
    }

    #[test]
    fn add_authority_encodes_header_and_actions() {
        let swig = key("2R9dXnRnnmhv56EFQoQ2W8tT7TD3NbatexdKsVePeqfM");
        let payer = key("He22apA5HwSjcguhdptPzLqinrg1FpN4KZ8NEKd9K99J");
        let acting = key("4rdy2ZRyJoas1B574qvdsCzCJcAAgK3xnMiZowH5fufR");
        let new_authority = key("H1TsbXsnHjxJ6AJbetXMCm9mpLJsQz5zotz1BUYK1q5");
        let actions = Actions::new()
            .token_limit(
                key("So11111111111111111111111111111111111111112"),
                100_000_000,
            )
            .program(key(TOKEN_PROGRAM));
        let instruction = add_authority_v1(swig, payer, acting, 0, new_authority, &actions);

        assert_eq!(instruction.accounts.len(), 4);
        assert!(instruction.accounts[3].is_signer);
        assert_eq!(
            &instruction.data[..16],
            &hex("01002000580001000200000000000000")
        );
        assert_eq!(instruction.data.len(), 137);
        assert_eq!(*instruction.data.last().expect("payload"), 3);
    }

    #[test]
    fn remove_authority_encodes_role() {
        let swig = key("2R9dXnRnnmhv56EFQoQ2W8tT7TD3NbatexdKsVePeqfM");
        let payer = key("He22apA5HwSjcguhdptPzLqinrg1FpN4KZ8NEKd9K99J");
        let acting = key("4rdy2ZRyJoas1B574qvdsCzCJcAAgK3xnMiZowH5fufR");
        let instruction = remove_authority_v1(swig, payer, acting, 0, 2);
        assert_eq!(
            &instruction.data,
            &hex("0200010000000000000000000200000003")
        );
    }

    #[test]
    fn create_session_encodes_duration_and_key() {
        let swig = key("2R9dXnRnnmhv56EFQoQ2W8tT7TD3NbatexdKsVePeqfM");
        let payer = key("He22apA5HwSjcguhdptPzLqinrg1FpN4KZ8NEKd9K99J");
        let acting = key("Eqxa9bNSyctgf3bmMBBJbEVjMmbVc6GFJ3WLo1NYMoX3");
        let session = key("3MVBkayxvhGEVTfqFEqtPGKVFRkAHFqM8xV6Saj1Tmbv");
        let instruction = create_session_v1(swig, payer, acting, 4, session, 8);
        assert_eq!(
            &instruction.data[..18],
            &hex("0500000004000000080000000000000022f6")
        );
        assert_eq!(instruction.data.len(), 49);
    }

    #[test]
    fn sign_v2_matches_reference_fixture() {
        let swig = key("2R9dXnRnnmhv56EFQoQ2W8tT7TD3NbatexdKsVePeqfM");
        let wallet = key("61XWFyNjK2vYPMh9TkJd5zU6r9nnSiAEXMK4nWPfR77f");
        let authority = key("J2psvdPzEHC99SBUmn48Gwx9YB3hPjDpaVkD2VCF6UZw");
        let inner = Instruction {
            program_id: key(TOKEN_PROGRAM),
            accounts: vec![
                AccountMeta::writable(key("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL")),
                AccountMeta::readonly(key("So11111111111111111111111111111111111111112")),
                AccountMeta::writable(key(TOKEN_PROGRAM)),
                AccountMeta::readonly(wallet),
            ],
            data: hex("0c801d2c040000000006"),
        };

        let instruction = sign_v2(swig, wallet, authority, 2, &[inner]);
        assert_eq!(
            instruction.data,
            hex("0b00130002000000010304040506010a000c801d2c04000000000602")
        );
        assert_eq!(instruction.accounts.len(), 7);
        assert!(instruction.accounts[2].is_signer);
        assert_eq!(instruction.accounts[3].pubkey, key(TOKEN_PROGRAM));
    }

    fn hex(text: &str) -> Vec<u8> {
        text.as_bytes()
            .chunks(2)
            .map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).expect("ascii"), 16).expect("hex")
            })
            .collect()
    }
}
