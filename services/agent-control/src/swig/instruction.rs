//! Swig instruction encoders.
//!
//! Only the instructions needed for agent spending enforcement are encoded:
//! wallet creation, authority management, session keys and signed execution.

use std::collections::HashMap;

use super::{
    actions::{Actions, EncodeError},
    find_swig_pda, find_swig_wallet_address, Pubkey, SWIG_PROGRAM_ID, SYSTEM_PROGRAM_ID,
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
pub fn create_v1(
    payer: Pubkey,
    id: [u8; 32],
    authority: Pubkey,
) -> Result<Instruction, EncodeError> {
    let (swig, bump) = find_swig_pda(&id)?;
    let (wallet, wallet_bump) = find_swig_wallet_address(&swig)?;
    let actions = Actions::new().all().encode()?;

    let mut data = Vec::with_capacity(72 + actions.len());
    data.extend_from_slice(&CREATE_V1.to_le_bytes());
    data.extend_from_slice(&AUTHORITY_TYPE_ED25519.to_le_bytes());
    data.extend_from_slice(&ED25519_PUBLIC_KEY_LEN.to_le_bytes());
    data.push(bump);
    data.push(wallet_bump);
    data.extend_from_slice(&id);
    data.extend_from_slice(&authority.to_bytes());
    data.extend_from_slice(&actions);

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
) -> Result<Instruction, EncodeError> {
    let encoded = actions.encode()?;
    let encoded_len = u16::try_from(encoded.len())
        .map_err(|_| EncodeError::ActionsTooLong { len: encoded.len() })?;
    let count = actions.count()?;

    let mut data = Vec::with_capacity(48 + encoded.len());
    data.extend_from_slice(&ADD_AUTHORITY_V1.to_le_bytes());
    data.extend_from_slice(&ED25519_PUBLIC_KEY_LEN.to_le_bytes());
    data.extend_from_slice(&encoded_len.to_le_bytes());
    data.extend_from_slice(&AUTHORITY_TYPE_ED25519.to_le_bytes());
    data.push(count);
    data.extend_from_slice(&[0u8; 3]);
    data.extend_from_slice(&acting_role_id.to_le_bytes());
    data.extend_from_slice(&new_authority.to_bytes());
    data.extend_from_slice(&encoded);
    data.push(AUTHORITY_INDEX_ADD);

    Ok(Instruction {
        program_id: SWIG_PROGRAM_ID,
        accounts: vec![
            AccountMeta::writable(swig),
            AccountMeta::writable_signer(payer),
            AccountMeta::readonly(SYSTEM_PROGRAM_ID),
            AccountMeta::readonly_signer(acting_authority),
        ],
        data,
    })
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
///
/// The Swig account and the wallet PDA are never outer signers: Swig signs for
/// the wallet with its seeds, so an inner signer flag on either is dropped.
pub fn sign_v2(
    swig: Pubkey,
    wallet: Pubkey,
    authority: Pubkey,
    role_id: u32,
    inner: &[Instruction],
) -> Result<Instruction, EncodeError> {
    let mut accounts = vec![
        AccountMeta::writable(swig),
        AccountMeta::writable(wallet),
        AccountMeta::readonly_signer(authority),
    ];
    let mut indices = HashMap::new();
    indices.insert(swig, 0usize);
    indices.insert(wallet, 1usize);
    indices.insert(authority, 2usize);

    let mut compact = Vec::new();
    compact.push(
        u8::try_from(inner.len())
            .map_err(|_| EncodeError::TooManyInstructions { count: inner.len() })?,
    );

    for instruction in inner {
        compact.push(account_index(accounts.len())?);
        accounts.push(AccountMeta::readonly(instruction.program_id));

        compact.push(u8::try_from(instruction.accounts.len()).map_err(|_| {
            EncodeError::TooManyInnerAccounts {
                count: instruction.accounts.len(),
            }
        })?);
        for meta in &instruction.accounts {
            let is_signer = meta.is_signer && meta.pubkey != swig && meta.pubkey != wallet;
            let index = match indices.get(&meta.pubkey).copied() {
                Some(index) => {
                    accounts[index].is_writable |= meta.is_writable;
                    accounts[index].is_signer |= is_signer;
                    index
                }
                None => {
                    let index = accounts.len();
                    account_index(index)?;
                    accounts.push(AccountMeta { is_signer, ..*meta });
                    indices.insert(meta.pubkey, index);
                    index
                }
            };
            compact.push(account_index(index)?);
        }

        let data_len = u16::try_from(instruction.data.len()).map_err(|_| {
            EncodeError::InstructionDataTooLong {
                len: instruction.data.len(),
            }
        })?;
        compact.extend_from_slice(&data_len.to_le_bytes());
        compact.extend_from_slice(&instruction.data);
    }

    let compact_len = u16::try_from(compact.len())
        .map_err(|_| EncodeError::PayloadTooLong { len: compact.len() })?;
    let mut data = Vec::with_capacity(8 + compact.len() + 1);
    data.extend_from_slice(&SIGN_V2.to_le_bytes());
    data.extend_from_slice(&compact_len.to_le_bytes());
    data.extend_from_slice(&role_id.to_le_bytes());
    data.extend_from_slice(&compact);
    data.push(AUTHORITY_INDEX_SIGN);

    Ok(Instruction {
        program_id: SWIG_PROGRAM_ID,
        accounts,
        data,
    })
}

fn account_index(index: usize) -> Result<u8, EncodeError> {
    u8::try_from(index).map_err(|_| EncodeError::AccountIndexOutOfRange { index })
}

/// One inner instruction of a `SignV2`, with every index pointing into the `SignV2` account list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactInstruction {
    pub program_index: u8,
    pub accounts: Vec<u8>,
    pub data: Vec<u8>,
}

/// A decoded `SignV2` for an Ed25519 role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignV2 {
    pub role_id: u32,
    pub instructions: Vec<CompactInstruction>,
    /// Index of the signing authority in the `SignV2` account list.
    pub authority_index: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignV2DecodeError {
    /// The data does not start with the `SignV2` discriminator.
    NotSignV2 { discriminator: Option<u16> },
    /// The lengths do not account for every byte, or the authority payload is not one index.
    Malformed,
}

/// Decodes the data [`sign_v2`] writes, and nothing else: the payload must be consumed exactly and
/// be followed by a one-byte Ed25519 authority index.
pub fn decode_sign_v2(data: &[u8]) -> Result<SignV2, SignV2DecodeError> {
    let discriminator = data
        .get(..2)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]));
    if discriminator != Some(SIGN_V2) {
        return Err(SignV2DecodeError::NotSignV2 { discriminator });
    }
    let mut reader = CompactReader { data, offset: 2 };
    let payload_len = usize::from(reader.u16()?);
    let role_id = reader.u32()?;
    let payload_end = reader
        .offset
        .checked_add(payload_len)
        .ok_or(SignV2DecodeError::Malformed)?;

    let count = reader.u8()?;
    let mut instructions = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let program_index = reader.u8()?;
        let account_count = reader.u8()?;
        let accounts = reader.take(usize::from(account_count))?.to_vec();
        let data_len = reader.u16()?;
        let data = reader.take(usize::from(data_len))?.to_vec();
        instructions.push(CompactInstruction {
            program_index,
            accounts,
            data,
        });
    }
    if reader.offset != payload_end {
        return Err(SignV2DecodeError::Malformed);
    }
    let authority_index = reader.u8()?;
    if reader.offset != data.len() {
        return Err(SignV2DecodeError::Malformed);
    }
    Ok(SignV2 {
        role_id,
        instructions,
        authority_index,
    })
}

struct CompactReader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl CompactReader<'_> {
    fn take(&mut self, len: usize) -> Result<&[u8], SignV2DecodeError> {
        let end = self
            .offset
            .checked_add(len)
            .filter(|end| *end <= self.data.len())
            .ok_or(SignV2DecodeError::Malformed)?;
        let bytes = &self.data[self.offset..end];
        self.offset = end;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, SignV2DecodeError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, SignV2DecodeError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, SignV2DecodeError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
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
        let instruction =
            add_authority_v1(swig, payer, acting, 0, new_authority, &actions).expect("encode");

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

        let instruction = sign_v2(swig, wallet, authority, 2, &[inner]).expect("encode");
        assert_eq!(
            instruction.data,
            hex("0b00130002000000010304040506010a000c801d2c04000000000602")
        );
        assert_eq!(instruction.accounts.len(), 7);
        assert!(instruction.accounts[2].is_signer);
        assert_eq!(instruction.accounts[3].pubkey, key(TOKEN_PROGRAM));
    }

    #[test]
    fn decode_sign_v2_inverts_the_reference_fixture() {
        let data = hex("0b00130002000000010304040506010a000c801d2c04000000000602");
        assert_eq!(
            decode_sign_v2(&data),
            Ok(SignV2 {
                role_id: 2,
                instructions: vec![CompactInstruction {
                    program_index: 3,
                    accounts: vec![4, 5, 6, 1],
                    data: hex("0c801d2c040000000006"),
                }],
                authority_index: 2,
            })
        );
    }

    #[test]
    fn decode_sign_v2_round_trips_several_inner_instructions() {
        let (swig, wallet, authority) = swig_wallet_authority();
        let inner = vec![
            token_instruction(vec![AccountMeta::writable(unique_key(1))], vec![1, 2, 3]),
            Instruction {
                program_id: unique_key(2),
                accounts: vec![AccountMeta::readonly(wallet), AccountMeta::readonly(swig)],
                data: Vec::new(),
            },
        ];
        let encoded = sign_v2(swig, wallet, authority, 7, &inner).expect("encode");
        let decoded = decode_sign_v2(&encoded.data).expect("decode");
        assert_eq!(decoded.role_id, 7);
        assert_eq!(decoded.authority_index, AUTHORITY_INDEX_SIGN);
        assert_eq!(decoded.instructions.len(), 2);
        for (compact, original) in decoded.instructions.iter().zip(&inner) {
            let account = |index: &u8| encoded.accounts[usize::from(*index)].pubkey;
            assert_eq!(account(&compact.program_index), original.program_id);
            let keys: Vec<Pubkey> = compact.accounts.iter().map(account).collect();
            let expected: Vec<Pubkey> = original.accounts.iter().map(|m| m.pubkey).collect();
            assert_eq!(keys, expected);
            assert_eq!(compact.data, original.data);
        }
    }

    #[test]
    fn decode_sign_v2_rejects_other_instructions_and_bad_lengths() {
        let data = hex("0b00130002000000010304040506010a000c801d2c04000000000602");
        let with = |edit: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = data.clone();
            edit(&mut bytes);
            decode_sign_v2(&bytes)
        };
        let malformed = Err(SignV2DecodeError::Malformed);
        assert_eq!(
            decode_sign_v2(&[]),
            Err(SignV2DecodeError::NotSignV2 {
                discriminator: None
            })
        );
        assert_eq!(
            with(&|d| d[0] = 1),
            Err(SignV2DecodeError::NotSignV2 {
                discriminator: Some(1)
            })
        );
        assert_eq!(with(&|d| d[2] += 1), malformed, "payload length too long");
        assert_eq!(with(&|d| d[2] -= 1), malformed, "payload length too short");
        assert_eq!(
            with(&|d| d.push(2)),
            malformed,
            "two-byte authority payload"
        );
        assert_eq!(
            with(&|d| d.truncate(d.len() - 1)),
            malformed,
            "no authority"
        );
        assert_eq!(with(&|d| d[8] = 2), malformed, "count past payload");
        for len in 0..data.len() {
            assert!(decode_sign_v2(&data[..len]).is_err(), "truncated to {len}");
        }
    }

    fn swig_wallet_authority() -> (Pubkey, Pubkey, Pubkey) {
        (
            key("2R9dXnRnnmhv56EFQoQ2W8tT7TD3NbatexdKsVePeqfM"),
            key("61XWFyNjK2vYPMh9TkJd5zU6r9nnSiAEXMK4nWPfR77f"),
            key("J2psvdPzEHC99SBUmn48Gwx9YB3hPjDpaVkD2VCF6UZw"),
        )
    }

    fn unique_key(n: usize) -> Pubkey {
        let mut bytes = [7u8; 32];
        bytes[..8].copy_from_slice(&(n as u64).to_le_bytes());
        Pubkey::from_bytes(bytes)
    }

    fn token_instruction(accounts: Vec<AccountMeta>, data: Vec<u8>) -> Instruction {
        Instruction {
            program_id: key(TOKEN_PROGRAM),
            accounts,
            data,
        }
    }

    #[test]
    fn sign_v2_never_marks_swig_or_wallet_as_outer_signer() {
        let (swig, wallet, authority) = swig_wallet_authority();
        let merchant = key("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
        let inner = token_instruction(
            vec![
                AccountMeta::writable_signer(swig),
                AccountMeta::readonly_signer(wallet),
                AccountMeta::readonly_signer(merchant),
            ],
            vec![12],
        );

        let instruction = sign_v2(swig, wallet, authority, 1, &[inner]).expect("encode");
        assert_eq!(instruction.accounts[0], AccountMeta::writable(swig));
        assert_eq!(instruction.accounts[1], AccountMeta::writable(wallet));
        assert_eq!(
            instruction.accounts[2],
            AccountMeta::readonly_signer(authority)
        );
        assert_eq!(
            instruction.accounts[4],
            AccountMeta::readonly_signer(merchant)
        );
    }

    #[test]
    fn sign_v2_rejects_more_than_255_inner_instructions() {
        let (swig, wallet, authority) = swig_wallet_authority();
        let inner = vec![token_instruction(Vec::new(), Vec::new()); 256];
        assert_eq!(
            sign_v2(swig, wallet, authority, 1, &inner),
            Err(EncodeError::TooManyInstructions { count: 256 })
        );
    }

    #[test]
    fn sign_v2_rejects_more_than_255_accounts_in_one_inner_instruction() {
        let (swig, wallet, authority) = swig_wallet_authority();
        let inner = token_instruction(vec![AccountMeta::readonly(swig); 256], Vec::new());
        assert_eq!(
            sign_v2(swig, wallet, authority, 1, &[inner]),
            Err(EncodeError::TooManyInnerAccounts { count: 256 })
        );
    }

    #[test]
    fn sign_v2_rejects_an_outer_account_index_past_255() {
        let (swig, wallet, authority) = swig_wallet_authority();
        let accounts = (0..255)
            .map(|n| AccountMeta::readonly(unique_key(n)))
            .collect();
        let inner = token_instruction(accounts, Vec::new());
        assert_eq!(
            sign_v2(swig, wallet, authority, 1, &[inner]),
            Err(EncodeError::AccountIndexOutOfRange { index: 256 })
        );
    }

    #[test]
    fn sign_v2_rejects_inner_data_past_u16() {
        let (swig, wallet, authority) = swig_wallet_authority();
        let inner = token_instruction(Vec::new(), vec![0u8; 65_536]);
        assert_eq!(
            sign_v2(swig, wallet, authority, 1, &[inner]),
            Err(EncodeError::InstructionDataTooLong { len: 65_536 })
        );
    }

    #[test]
    fn sign_v2_rejects_compact_payload_past_u16() {
        let (swig, wallet, authority) = swig_wallet_authority();
        let inner = vec![token_instruction(Vec::new(), vec![0u8; 40_000]); 2];
        assert_eq!(
            sign_v2(swig, wallet, authority, 1, &inner),
            Err(EncodeError::PayloadTooLong { len: 80_009 })
        );
    }

    #[test]
    fn add_authority_rejects_more_than_255_actions() {
        let (swig, payer, acting) = swig_wallet_authority();
        let actions = (0..256).fold(Actions::new(), |actions, _| actions.all());
        assert_eq!(
            add_authority_v1(swig, payer, acting, 0, payer, &actions),
            Err(EncodeError::TooManyActions { count: 256 })
        );
    }

    #[test]
    fn add_authority_rejects_actions_longer_than_u16() {
        let (swig, payer, acting) = swig_wallet_authority();
        let mint = key("So11111111111111111111111111111111111111112");
        let actions = (0..1_400).fold(Actions::new(), |actions, _| actions.token_limit(mint, 1));
        assert_eq!(
            add_authority_v1(swig, payer, acting, 0, payer, &actions),
            Err(EncodeError::ActionsTooLong { len: 67_200 })
        );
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
