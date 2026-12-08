//! Pre-signature transaction inspection (AC-05).
//!
//! [`inspect`] decodes raw wire bytes and checks them against a declared payment intent and a
//! policy snapshot. It is pure: the caller supplies the policy, so a stale mirror is the caller's
//! concern. Simulation and balance-delta checks are a later stage and are not modelled here.

pub mod wire;

#[cfg(test)]
mod tests;

pub use wire::{
    decode_transaction, AccountRef, Address, CompiledInstruction, DecodeError, Message,
};

pub const COMPUTE_BUDGET_PROGRAM: Address = Address([
    3, 6, 70, 111, 229, 33, 23, 50, 255, 236, 173, 186, 114, 195, 155, 231, 188, 140, 229, 187,
    197, 247, 18, 107, 44, 67, 155, 58, 64, 0, 0, 0,
]);
pub const TOKEN_PROGRAM: Address = Address([
    6, 221, 246, 225, 215, 101, 161, 147, 217, 203, 225, 70, 206, 235, 121, 172, 28, 180, 133, 237,
    95, 91, 55, 145, 58, 140, 245, 133, 126, 255, 0, 169,
]);
pub const TOKEN_2022_PROGRAM: Address = Address([
    6, 221, 246, 225, 238, 117, 143, 222, 24, 66, 93, 188, 228, 108, 205, 218, 182, 26, 252, 77,
    131, 185, 13, 39, 254, 189, 249, 40, 216, 161, 139, 252,
]);

const TOKEN_TRANSFER: u8 = 3;
const TOKEN_TRANSFER_CHECKED: u8 = 12;

/// The payment the agent says it is making. Every field must match the transaction exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaymentIntent {
    pub payer: Address,
    pub source_token_account: Address,
    pub destination_token_account: Address,
    pub mint: Address,
    pub amount: u64,
    pub decimals: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MintLimit {
    pub mint: Address,
    pub per_payment_limit: u64,
}

/// A point-in-time copy of the agent's policy. A mint absent from `mints` is not allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicySnapshot {
    pub mints: Vec<MintLimit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferKind {
    Transfer,
    TransferChecked,
}

/// The single token transfer an allowed transaction performs. `mint` and `decimals` are present
/// only for `TransferChecked`; a plain `Transfer` does not name its mint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenTransfer {
    pub token_program: Address,
    pub kind: TransferKind,
    pub source: Address,
    pub mint: Option<Address>,
    pub destination: Address,
    pub authority: Address,
    pub amount: u64,
    pub decimals: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DenyReason {
    UnknownProgram {
        instruction: usize,
        program: Address,
    },
    ProgramFromLookupTable {
        instruction: usize,
    },
    AccountFromLookupTable {
        instruction: usize,
    },
    UnsupportedTokenInstruction {
        instruction: usize,
        discriminator: Option<u8>,
    },
    MalformedInstruction {
        instruction: usize,
    },
    NoTransfer,
    MultipleTransfers,
    SourceMismatch,
    DestinationMismatch,
    AuthorityMismatch,
    MintMismatch,
    DecimalsMismatch,
    AmountMismatch,
    MintNotAllowed,
    AmountAboveLimit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow(TokenTransfer),
    Deny(DenyReason),
    Undecodable(DecodeError),
}

pub fn inspect(wire: &[u8], intent: &PaymentIntent, policy: &PolicySnapshot) -> Verdict {
    let transaction = match decode_transaction(wire) {
        Ok(transaction) => transaction,
        Err(error) => return Verdict::Undecodable(error),
    };
    match check(&transaction.message, intent, policy) {
        Ok(transfer) => Verdict::Allow(transfer),
        Err(reason) => Verdict::Deny(reason),
    }
}

fn check(
    message: &Message,
    intent: &PaymentIntent,
    policy: &PolicySnapshot,
) -> Result<TokenTransfer, DenyReason> {
    let mut transfers = Vec::new();
    for (index, instruction) in message.instructions.iter().enumerate() {
        let program = match message.account(instruction.program_id_index) {
            Some(AccountRef::Static(program)) => program,
            _ => return Err(DenyReason::ProgramFromLookupTable { instruction: index }),
        };
        if program == COMPUTE_BUDGET_PROGRAM {
            check_compute_budget(index, instruction)?;
        } else if program == TOKEN_PROGRAM || program == TOKEN_2022_PROGRAM {
            transfers.push(decode_token_transfer(index, program, instruction, message)?);
        } else {
            return Err(DenyReason::UnknownProgram {
                instruction: index,
                program,
            });
        }
    }

    let transfer = match transfers.len() {
        0 => return Err(DenyReason::NoTransfer),
        1 => transfers.remove(0),
        _ => return Err(DenyReason::MultipleTransfers),
    };
    match_intent(&transfer, intent)?;
    check_policy(&transfer, intent, policy)?;
    Ok(transfer)
}

fn check_compute_budget(index: usize, instruction: &CompiledInstruction) -> Result<(), DenyReason> {
    let expected_len = match instruction.data.first() {
        Some(1 | 2 | 4) => 5,
        Some(3) => 9,
        _ => 0,
    };
    if expected_len == 0
        || instruction.data.len() != expected_len
        || !instruction.accounts.is_empty()
    {
        return Err(DenyReason::MalformedInstruction { instruction: index });
    }
    Ok(())
}

fn decode_token_transfer(
    index: usize,
    token_program: Address,
    instruction: &CompiledInstruction,
    message: &Message,
) -> Result<TokenTransfer, DenyReason> {
    let data = &instruction.data;
    let (kind, account_count, data_len) = match data.first() {
        Some(&TOKEN_TRANSFER) => (TransferKind::Transfer, 3, 9),
        Some(&TOKEN_TRANSFER_CHECKED) => (TransferKind::TransferChecked, 4, 10),
        other => {
            return Err(DenyReason::UnsupportedTokenInstruction {
                instruction: index,
                discriminator: other.copied(),
            })
        }
    };
    if data.len() != data_len || instruction.accounts.len() != account_count {
        return Err(DenyReason::MalformedInstruction { instruction: index });
    }
    let mut accounts = Vec::with_capacity(account_count);
    for account_index in &instruction.accounts {
        match message.account(*account_index) {
            Some(AccountRef::Static(address)) => accounts.push(address),
            _ => return Err(DenyReason::AccountFromLookupTable { instruction: index }),
        }
    }
    let mut amount = [0u8; 8];
    amount.copy_from_slice(&data[1..9]);
    let amount = u64::from_le_bytes(amount);
    Ok(match kind {
        TransferKind::Transfer => TokenTransfer {
            token_program,
            kind,
            source: accounts[0],
            mint: None,
            destination: accounts[1],
            authority: accounts[2],
            amount,
            decimals: None,
        },
        TransferKind::TransferChecked => TokenTransfer {
            token_program,
            kind,
            source: accounts[0],
            mint: Some(accounts[1]),
            destination: accounts[2],
            authority: accounts[3],
            amount,
            decimals: Some(data[9]),
        },
    })
}

fn match_intent(transfer: &TokenTransfer, intent: &PaymentIntent) -> Result<(), DenyReason> {
    if transfer.source != intent.source_token_account {
        return Err(DenyReason::SourceMismatch);
    }
    if transfer.destination != intent.destination_token_account {
        return Err(DenyReason::DestinationMismatch);
    }
    if transfer.authority != intent.payer {
        return Err(DenyReason::AuthorityMismatch);
    }
    if transfer.mint.is_some_and(|mint| mint != intent.mint) {
        return Err(DenyReason::MintMismatch);
    }
    if transfer
        .decimals
        .is_some_and(|decimals| decimals != intent.decimals)
    {
        return Err(DenyReason::DecimalsMismatch);
    }
    if transfer.amount != intent.amount {
        return Err(DenyReason::AmountMismatch);
    }
    Ok(())
}

fn check_policy(
    transfer: &TokenTransfer,
    intent: &PaymentIntent,
    policy: &PolicySnapshot,
) -> Result<(), DenyReason> {
    let limit = policy
        .mints
        .iter()
        .find(|entry| entry.mint == intent.mint)
        .ok_or(DenyReason::MintNotAllowed)?;
    if transfer.amount > limit.per_payment_limit {
        return Err(DenyReason::AmountAboveLimit);
    }
    Ok(())
}
