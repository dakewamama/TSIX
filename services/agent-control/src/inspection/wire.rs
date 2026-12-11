//! Solana wire-format transaction decoder for legacy and v0 messages.
//!
//! Every read is bounds-checked and every failure is a [`DecodeError`]; no input panics.

pub const MAX_TRANSACTION_SIZE: usize = 1232;
const SIGNATURE_LENGTH: usize = 64;
const VERSION_PREFIX: u8 = 0x80;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Address(pub [u8; 32]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signature(pub [u8; SIGNATURE_LENGTH]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageVersion {
    Legacy,
    V0,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageHeader {
    pub num_required_signatures: u8,
    pub num_readonly_signed: u8,
    pub num_readonly_unsigned: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledInstruction {
    pub program_id_index: u8,
    pub accounts: Vec<u8>,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddressTableLookup {
    pub account_key: Address,
    pub writable_indexes: Vec<u8>,
    pub readonly_indexes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub version: MessageVersion,
    pub header: MessageHeader,
    pub account_keys: Vec<Address>,
    pub recent_blockhash: [u8; 32],
    pub instructions: Vec<CompiledInstruction>,
    pub address_table_lookups: Vec<AddressTableLookup>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedTransaction {
    pub signatures: Vec<Signature>,
    pub message: Message,
}

/// Where an instruction's account index points once lookup tables are taken into account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountRef {
    Static(Address),
    LookupTable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    TooLarge,
    UnexpectedEnd,
    NonCanonicalLength,
    UnsupportedVersion(u8),
    SignatureCountMismatch,
    InvalidHeader,
    DuplicateAccountKey,
    AccountIndexOutOfRange,
    TrailingBytes,
}

impl Message {
    pub fn loaded_account_count(&self) -> usize {
        self.address_table_lookups
            .iter()
            .map(|l| l.writable_indexes.len() + l.readonly_indexes.len())
            .sum()
    }

    pub fn account(&self, index: u8) -> Option<AccountRef> {
        let index = usize::from(index);
        if let Some(key) = self.account_keys.get(index) {
            return Some(AccountRef::Static(*key));
        }
        (index < self.account_keys.len() + self.loaded_account_count())
            .then_some(AccountRef::LookupTable)
    }

    pub fn is_signer(&self, index: u8) -> bool {
        index < self.header.num_required_signatures
    }
}

pub fn decode_transaction(bytes: &[u8]) -> Result<DecodedTransaction, DecodeError> {
    if bytes.len() > MAX_TRANSACTION_SIZE {
        return Err(DecodeError::TooLarge);
    }
    let mut reader = Reader { bytes, offset: 0 };
    let signature_count = reader.compact_u16()?;
    let mut signatures = Vec::with_capacity(signature_count.min(bytes.len() / SIGNATURE_LENGTH));
    for _ in 0..signature_count {
        signatures.push(Signature(reader.array()?));
    }
    let message = decode_message(&mut reader)?;
    if reader.offset != bytes.len() {
        return Err(DecodeError::TrailingBytes);
    }
    if signatures.len() != usize::from(message.header.num_required_signatures) {
        return Err(DecodeError::SignatureCountMismatch);
    }
    Ok(DecodedTransaction {
        signatures,
        message,
    })
}

fn decode_message(reader: &mut Reader<'_>) -> Result<Message, DecodeError> {
    let first = reader.u8()?;
    let (version, num_required_signatures) = if first & VERSION_PREFIX != 0 {
        match first & !VERSION_PREFIX {
            0 => (MessageVersion::V0, reader.u8()?),
            other => return Err(DecodeError::UnsupportedVersion(other)),
        }
    } else {
        (MessageVersion::Legacy, first)
    };
    let header = MessageHeader {
        num_required_signatures,
        num_readonly_signed: reader.u8()?,
        num_readonly_unsigned: reader.u8()?,
    };

    let key_count = reader.compact_u16()?;
    let mut account_keys = Vec::with_capacity(key_count.min(reader.remaining() / 32));
    for _ in 0..key_count {
        let key = Address(reader.array()?);
        if account_keys.contains(&key) {
            return Err(DecodeError::DuplicateAccountKey);
        }
        account_keys.push(key);
    }
    validate_header(&header, account_keys.len())?;

    let recent_blockhash = reader.array()?;

    let instruction_count = reader.compact_u16()?;
    let mut instructions = Vec::with_capacity(instruction_count.min(reader.remaining()));
    for _ in 0..instruction_count {
        let program_id_index = reader.u8()?;
        let accounts = reader.vec()?;
        let data = reader.vec()?;
        instructions.push(CompiledInstruction {
            program_id_index,
            accounts,
            data,
        });
    }

    let mut address_table_lookups = Vec::new();
    if version == MessageVersion::V0 {
        let lookup_count = reader.compact_u16()?;
        for _ in 0..lookup_count {
            let account_key = Address(reader.array()?);
            let writable_indexes = reader.vec()?;
            let readonly_indexes = reader.vec()?;
            address_table_lookups.push(AddressTableLookup {
                account_key,
                writable_indexes,
                readonly_indexes,
            });
        }
    }

    let message = Message {
        version,
        header,
        account_keys,
        recent_blockhash,
        instructions,
        address_table_lookups,
    };
    let total_accounts = message.account_keys.len() + message.loaded_account_count();
    if total_accounts > 256 {
        return Err(DecodeError::AccountIndexOutOfRange);
    }
    let in_range = |index: &u8| usize::from(*index) < total_accounts;
    if !message
        .instructions
        .iter()
        .all(|ix| in_range(&ix.program_id_index) && ix.accounts.iter().all(in_range))
    {
        return Err(DecodeError::AccountIndexOutOfRange);
    }
    Ok(message)
}

fn validate_header(header: &MessageHeader, key_count: usize) -> Result<(), DecodeError> {
    let signed = usize::from(header.num_required_signatures);
    let readonly_signed = usize::from(header.num_readonly_signed);
    let readonly_unsigned = usize::from(header.num_readonly_unsigned);
    let valid = signed >= 1
        && signed <= key_count
        && readonly_signed < signed
        && readonly_unsigned <= key_count - signed;
    if valid {
        Ok(())
    } else {
        Err(DecodeError::InvalidHeader)
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl Reader<'_> {
    fn remaining(&self) -> usize {
        self.bytes.len() - self.offset
    }

    fn take(&mut self, len: usize) -> Result<&[u8], DecodeError> {
        let end = self
            .offset
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(DecodeError::UnexpectedEnd)?;
        let slice = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn vec(&mut self) -> Result<Vec<u8>, DecodeError> {
        let len = self.compact_u16()?;
        Ok(self.take(len)?.to_vec())
    }

    /// Reads a compact-u16 (Solana short_vec) length, rejecting aliased and overflowing encodings.
    fn compact_u16(&mut self) -> Result<usize, DecodeError> {
        let mut value = 0usize;
        for position in 0..3 {
            let byte = self.u8()?;
            if position > 0 && byte == 0 {
                return Err(DecodeError::NonCanonicalLength);
            }
            if position == 2 && byte > 0x03 {
                return Err(DecodeError::NonCanonicalLength);
            }
            value |= usize::from(byte & 0x7f) << (7 * position);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DecodeError::NonCanonicalLength)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compact(bytes: &[u8]) -> Result<usize, DecodeError> {
        Reader { bytes, offset: 0 }.compact_u16()
    }

    #[test]
    fn compact_u16_matches_short_vec_encoding() {
        assert_eq!(compact(&[0x00]), Ok(0));
        assert_eq!(compact(&[0x7f]), Ok(0x7f));
        assert_eq!(compact(&[0x80, 0x01]), Ok(0x80));
        assert_eq!(compact(&[0xff, 0x7f]), Ok(0x3fff));
        assert_eq!(compact(&[0x80, 0x80, 0x01]), Ok(0x4000));
        assert_eq!(compact(&[0xff, 0xff, 0x03]), Ok(0xffff));
    }

    #[test]
    fn compact_u16_rejects_aliases_overflow_and_truncation() {
        assert_eq!(compact(&[0x80, 0x00]), Err(DecodeError::NonCanonicalLength));
        assert_eq!(
            compact(&[0x80, 0x80, 0x00]),
            Err(DecodeError::NonCanonicalLength)
        );
        assert_eq!(
            compact(&[0xff, 0xff, 0x04]),
            Err(DecodeError::NonCanonicalLength)
        );
        assert_eq!(
            compact(&[0xff, 0xff, 0x83]),
            Err(DecodeError::NonCanonicalLength)
        );
        assert_eq!(compact(&[]), Err(DecodeError::UnexpectedEnd));
        assert_eq!(compact(&[0x80]), Err(DecodeError::UnexpectedEnd));
    }
}
