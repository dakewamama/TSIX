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

const SET_COMPUTE_UNIT_LIMIT: u8 = 2;
const SET_COMPUTE_UNIT_PRICE: u8 = 3;

/// Compute units the runtime grants each instruction when the transaction sets no limit, and the
/// per-transaction ceiling. Agave `compute-budget` crate: `DEFAULT_INSTRUCTION_COMPUTE_UNIT_LIMIT`
/// and `MAX_COMPUTE_UNIT_LIMIT`. Builtins such as ComputeBudget get less than the default since
/// SIMD-0170, so charging every instruction the default overestimates the fee, never underestimates.
pub const DEFAULT_INSTRUCTION_COMPUTE_UNIT_LIMIT: u64 = 200_000;
pub const MAX_COMPUTE_UNIT_LIMIT: u64 = 1_400_000;
const MICRO_LAMPORTS_PER_LAMPORT: u128 = 1_000_000;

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
    /// Highest priority fee, in lamports, the fee payer may be charged.
    pub max_priority_fee_lamports: u64,
}

/// The single `TransferChecked` an allowed transaction performs. The token program rejects the
/// instruction unless `mint` is the source account's mint and `decimals` are the mint's decimals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenTransfer {
    pub token_program: Address,
    pub source: Address,
    pub mint: Address,
    pub destination: Address,
    pub authority: Address,
    pub amount: u64,
    pub decimals: u8,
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
    UncheckedTransfer {
        instruction: usize,
    },
    UnsupportedComputeBudgetInstruction {
        instruction: usize,
        discriminator: Option<u8>,
    },
    DuplicateComputeBudgetInstruction {
        instruction: usize,
    },
    PriorityFeeAboveCap,
    FeePayerMismatch,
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
    if message.account_keys.first() != Some(&intent.payer) {
        return Err(DenyReason::FeePayerMismatch);
    }
    let mut budget = ComputeBudget::default();
    let mut transfers = Vec::new();
    for (index, instruction) in message.instructions.iter().enumerate() {
        let program = match message.account(instruction.program_id_index) {
            Some(AccountRef::Static(program)) => program,
            _ => return Err(DenyReason::ProgramFromLookupTable { instruction: index }),
        };
        if program == COMPUTE_BUDGET_PROGRAM {
            budget.apply(index, instruction)?;
        } else if program == TOKEN_PROGRAM || program == TOKEN_2022_PROGRAM {
            transfers.push(decode_token_transfer(index, program, instruction, message)?);
        } else {
            return Err(DenyReason::UnknownProgram {
                instruction: index,
                program,
            });
        }
    }

    match budget.priority_fee_lamports(message.instructions.len()) {
        Some(fee) if fee <= policy.max_priority_fee_lamports => {}
        _ => return Err(DenyReason::PriorityFeeAboveCap),
    }

    let transfer = match transfers.len() {
        0 => return Err(DenyReason::NoTransfer),
        1 => transfers.remove(0),
        _ => return Err(DenyReason::MultipleTransfers),
    };
    match_intent(&transfer, intent)?;
    check_policy(&transfer, policy)?;
    Ok(transfer)
}

/// The compute unit limit and price a transaction requests. Heap frame and loaded-accounts size
/// requests are denied: a single token transfer needs neither.
#[derive(Default)]
struct ComputeBudget {
    unit_limit: Option<u32>,
    unit_price_micro_lamports: Option<u64>,
}

impl ComputeBudget {
    fn apply(&mut self, index: usize, instruction: &CompiledInstruction) -> Result<(), DenyReason> {
        let data = &instruction.data;
        let (slot_taken, data_len) = match data.first() {
            Some(&SET_COMPUTE_UNIT_LIMIT) => (self.unit_limit.is_some(), 5),
            Some(&SET_COMPUTE_UNIT_PRICE) => (self.unit_price_micro_lamports.is_some(), 9),
            other => {
                return Err(DenyReason::UnsupportedComputeBudgetInstruction {
                    instruction: index,
                    discriminator: other.copied(),
                })
            }
        };
        if data.len() != data_len || !instruction.accounts.is_empty() {
            return Err(DenyReason::MalformedInstruction { instruction: index });
        }
        if slot_taken {
            return Err(DenyReason::DuplicateComputeBudgetInstruction { instruction: index });
        }
        if data_len == 5 {
            let mut limit = [0u8; 4];
            limit.copy_from_slice(&data[1..5]);
            self.unit_limit = Some(u32::from_le_bytes(limit));
        } else {
            let mut price = [0u8; 8];
            price.copy_from_slice(&data[1..9]);
            self.unit_price_micro_lamports = Some(u64::from_le_bytes(price));
        }
        Ok(())
    }

    /// `ceil(limit * price / 1_000_000)`, rounded up so the cap is never exceeded. `None` when the
    /// fee does not fit in a `u64`. Without an explicit limit, every instruction is charged the
    /// runtime default, capped at the transaction maximum.
    fn priority_fee_lamports(&self, instruction_count: usize) -> Option<u64> {
        let limit = match self.unit_limit {
            Some(limit) => u128::from(limit),
            None => u128::from(
                u64::try_from(instruction_count)
                    .ok()?
                    .checked_mul(DEFAULT_INSTRUCTION_COMPUTE_UNIT_LIMIT)?
                    .min(MAX_COMPUTE_UNIT_LIMIT),
            ),
        };
        let price = u128::from(self.unit_price_micro_lamports.unwrap_or(0));
        let micro_lamports = limit.checked_mul(price)?;
        u64::try_from(micro_lamports.div_ceil(MICRO_LAMPORTS_PER_LAMPORT)).ok()
    }
}

fn decode_token_transfer(
    index: usize,
    token_program: Address,
    instruction: &CompiledInstruction,
    message: &Message,
) -> Result<TokenTransfer, DenyReason> {
    let data = &instruction.data;
    match data.first() {
        Some(&TOKEN_TRANSFER_CHECKED) => {}
        Some(&TOKEN_TRANSFER) => return Err(DenyReason::UncheckedTransfer { instruction: index }),
        other => {
            return Err(DenyReason::UnsupportedTokenInstruction {
                instruction: index,
                discriminator: other.copied(),
            })
        }
    }
    if data.len() != 10 || instruction.accounts.len() != 4 {
        return Err(DenyReason::MalformedInstruction { instruction: index });
    }
    let mut accounts = Vec::with_capacity(4);
    for account_index in &instruction.accounts {
        match message.account(*account_index) {
            Some(AccountRef::Static(address)) => accounts.push(address),
            _ => return Err(DenyReason::AccountFromLookupTable { instruction: index }),
        }
    }
    let mut amount = [0u8; 8];
    amount.copy_from_slice(&data[1..9]);
    let amount = u64::from_le_bytes(amount);
    Ok(TokenTransfer {
        token_program,
        source: accounts[0],
        mint: accounts[1],
        destination: accounts[2],
        authority: accounts[3],
        amount,
        decimals: data[9],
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
    if transfer.mint != intent.mint {
        return Err(DenyReason::MintMismatch);
    }
    if transfer.decimals != intent.decimals {
        return Err(DenyReason::DecimalsMismatch);
    }
    if transfer.amount != intent.amount {
        return Err(DenyReason::AmountMismatch);
    }
    Ok(())
}

fn check_policy(transfer: &TokenTransfer, policy: &PolicySnapshot) -> Result<(), DenyReason> {
    let limit = policy
        .mints
        .iter()
        .find(|entry| entry.mint == transfer.mint)
        .ok_or(DenyReason::MintNotAllowed)?;
    if transfer.amount > limit.per_payment_limit {
        return Err(DenyReason::AmountAboveLimit);
    }
    Ok(())
}
