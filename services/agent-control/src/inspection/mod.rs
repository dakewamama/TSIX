//! Pre-signature transaction inspection (AC-05).
//!
//! [`inspect`] decodes raw wire bytes and checks them against a declared payment intent and a
//! policy snapshot. It is pure: the caller supplies the policy and the agent's Swig binding, so a
//! stale mirror is the caller's concern. Simulation and balance-delta checks are a later stage and
//! are not modelled here.
//!
//! Two payment shapes are accepted, each beside optional compute budget instructions: a direct
//! `TransferChecked`, and a Swig `SignV2` for the bound account and role that wraps exactly one
//! `TransferChecked` from the Swig wallet's associated token account.

pub mod wire;

#[cfg(test)]
pub(crate) mod tests;

pub use wire::{
    decode_transaction, AccountRef, Address, CompiledInstruction, DecodeError, Message,
};

use crate::swig::{
    decode_sign_v2, find_program_address, find_swig_wallet_address, Pubkey, SignV2DecodeError,
    SWIG_PROGRAM_ID,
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
pub const ASSOCIATED_TOKEN_PROGRAM: Address = Address([
    140, 151, 37, 143, 78, 36, 137, 241, 187, 61, 16, 41, 20, 142, 13, 131, 11, 90, 19, 153, 218,
    255, 16, 132, 4, 142, 123, 216, 219, 233, 248, 89,
]);
pub const SWIG_PROGRAM: Address = Address(SWIG_PROGRAM_ID.to_bytes());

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

/// The agent's Swig account, its role id in that account and the role's Ed25519 authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwigBinding {
    pub account: Address,
    pub role_id: u32,
    pub authority: Address,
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
    /// A Swig instruction other than `SignV2`.
    UnsupportedSwigInstruction {
        instruction: usize,
        discriminator: Option<u16>,
    },
    /// The `SignV2` acts on a Swig account other than the bound one.
    SwigAccountMismatch,
    /// The `SignV2` wallet account is not the bound Swig account's wallet address.
    SwigWalletMismatch,
    /// The `SignV2` acts for a role other than the bound one.
    SwigRoleMismatch,
    /// The `SignV2` authority is not the bound authority, or does not sign the transaction.
    SwigAuthorityMismatch,
    /// The `SignV2` wraps other than exactly one inner instruction.
    SwigInnerInstructionCount {
        instruction: usize,
    },
    /// The `SignV2` inner instruction targets a program other than SPL Token or Token-2022.
    UnknownInnerProgram {
        instruction: usize,
        program: Address,
    },
    /// The wrapped transfer is not authorized by the Swig wallet address.
    SwigTransferAuthorityMismatch,
    /// The wrapped transfer does not debit the Swig wallet's associated token account for the mint.
    SwigSourceMismatch,
    /// The declared payer is not the bound agent authority.
    PayerNotAgentAuthority,
    /// The declared source is not the Swig wallet's associated token account for the mint.
    IntentSourceNotSwigTokenAccount,
    /// A bare token transfer by an agent bound to a Swig role, which would bypass the on-chain limit.
    SwigRequired,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow(TokenTransfer),
    Deny(DenyReason),
    Undecodable(DecodeError),
}

/// Without a `binding`, a Swig instruction is an unknown program.
pub fn inspect(
    wire: &[u8],
    intent: &PaymentIntent,
    policy: &PolicySnapshot,
    binding: Option<&SwigBinding>,
) -> Verdict {
    let transaction = match decode_transaction(wire) {
        Ok(transaction) => transaction,
        Err(error) => return Verdict::Undecodable(error),
    };
    match check(&transaction.message, intent, policy, binding) {
        Ok(transfer) => Verdict::Allow(transfer),
        Err(reason) => Verdict::Deny(reason),
    }
}

/// Who authorizes the transfer.
enum Route {
    Direct,
    Swig { wallet: Address, authority: Address },
}

fn check(
    message: &Message,
    intent: &PaymentIntent,
    policy: &PolicySnapshot,
    binding: Option<&SwigBinding>,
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
            let resolve = |account_index| match message.account(account_index) {
                Some(AccountRef::Static(address)) => Ok(address),
                _ => Err(DenyReason::AccountFromLookupTable { instruction: index }),
            };
            let transfer = decode_token_transfer(
                index,
                program,
                &instruction.data,
                &instruction.accounts,
                resolve,
            )?;
            transfers.push((transfer, Route::Direct));
        } else if let Some(binding) = binding.filter(|_| program == SWIG_PROGRAM) {
            transfers.push(decode_swig_transfer(index, instruction, message, binding)?);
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

    let (transfer, route) = match transfers.len() {
        0 => return Err(DenyReason::NoTransfer),
        1 => transfers.remove(0),
        _ => return Err(DenyReason::MultipleTransfers),
    };
    let authority = match route {
        Route::Direct if binding.is_some() => return Err(DenyReason::SwigRequired),
        Route::Direct => intent.payer,
        Route::Swig { wallet, authority } => {
            check_swig_transfer(&transfer, wallet, authority, intent)?;
            wallet
        }
    };
    match_intent(&transfer, intent, authority)?;
    check_policy(&transfer, policy)?;
    Ok(transfer)
}

/// Checks a `SignV2` against the binding and decodes its single inner `TransferChecked`. The inner
/// instruction's indexes point into the `SignV2` account list, which must hold only static keys.
fn decode_swig_transfer(
    index: usize,
    instruction: &CompiledInstruction,
    message: &Message,
    binding: &SwigBinding,
) -> Result<(TokenTransfer, Route), DenyReason> {
    let sign = decode_sign_v2(&instruction.data).map_err(|error| match error {
        SignV2DecodeError::NotSignV2 { discriminator } => DenyReason::UnsupportedSwigInstruction {
            instruction: index,
            discriminator,
        },
        SignV2DecodeError::Malformed => DenyReason::MalformedInstruction { instruction: index },
    })?;
    let mut accounts = Vec::with_capacity(instruction.accounts.len());
    for account_index in &instruction.accounts {
        match message.account(*account_index) {
            Some(AccountRef::Static(address)) => accounts.push(address),
            _ => return Err(DenyReason::AccountFromLookupTable { instruction: index }),
        }
    }

    if accounts.first() != Some(&binding.account) {
        return Err(DenyReason::SwigAccountMismatch);
    }
    let wallet = find_swig_wallet_address(&Pubkey::from_bytes(binding.account.0))
        .map(|(wallet, _)| Address(wallet.to_bytes()))
        .map_err(|_| DenyReason::SwigWalletMismatch)?;
    if accounts.get(1) != Some(&wallet) {
        return Err(DenyReason::SwigWalletMismatch);
    }
    if sign.role_id != binding.role_id {
        return Err(DenyReason::SwigRoleMismatch);
    }
    let authority_index = usize::from(sign.authority_index);
    let signed = instruction
        .accounts
        .get(authority_index)
        .is_some_and(|key_index| message.is_signer(*key_index));
    if !signed || accounts.get(authority_index) != Some(&binding.authority) {
        return Err(DenyReason::SwigAuthorityMismatch);
    }

    let [inner] = sign.instructions.as_slice() else {
        return Err(DenyReason::SwigInnerInstructionCount { instruction: index });
    };
    let program = *accounts
        .get(usize::from(inner.program_index))
        .ok_or(DenyReason::MalformedInstruction { instruction: index })?;
    if program != TOKEN_PROGRAM && program != TOKEN_2022_PROGRAM {
        return Err(DenyReason::UnknownInnerProgram {
            instruction: index,
            program,
        });
    }
    let resolve = |account_index: u8| {
        accounts
            .get(usize::from(account_index))
            .copied()
            .ok_or(DenyReason::MalformedInstruction { instruction: index })
    };
    let transfer = decode_token_transfer(index, program, &inner.data, &inner.accounts, resolve)?;
    Ok((
        transfer,
        Route::Swig {
            wallet,
            authority: binding.authority,
        },
    ))
}

/// The wrapped transfer must move the Swig wallet's own tokens, and the declared payment must name
/// the bound authority as payer and the wallet's token account as source.
fn check_swig_transfer(
    transfer: &TokenTransfer,
    wallet: Address,
    authority: Address,
    intent: &PaymentIntent,
) -> Result<(), DenyReason> {
    if transfer.authority != wallet {
        return Err(DenyReason::SwigTransferAuthorityMismatch);
    }
    let source = associated_token_account(wallet, transfer.token_program, transfer.mint)
        .ok_or(DenyReason::SwigSourceMismatch)?;
    if transfer.source != source {
        return Err(DenyReason::SwigSourceMismatch);
    }
    if intent.payer != authority {
        return Err(DenyReason::PayerNotAgentAuthority);
    }
    if intent.source_token_account != source {
        return Err(DenyReason::IntentSourceNotSwigTokenAccount);
    }
    Ok(())
}

/// The associated token account of `owner` for `mint` under `token_program`.
pub fn associated_token_account(
    owner: Address,
    token_program: Address,
    mint: Address,
) -> Option<Address> {
    find_program_address(
        &[&owner.0, &token_program.0, &mint.0],
        &Pubkey::from_bytes(ASSOCIATED_TOKEN_PROGRAM.0),
    )
    .ok()
    .map(|(address, _)| Address(address.to_bytes()))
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
    data: &[u8],
    account_indexes: &[u8],
    resolve: impl Fn(u8) -> Result<Address, DenyReason>,
) -> Result<TokenTransfer, DenyReason> {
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
    if data.len() != 10 || account_indexes.len() != 4 {
        return Err(DenyReason::MalformedInstruction { instruction: index });
    }
    let mut accounts = Vec::with_capacity(4);
    for account_index in account_indexes {
        accounts.push(resolve(*account_index)?);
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

/// `authority` is the account that must authorize the transfer: the payer for a direct transfer,
/// the Swig wallet address for a `SignV2`.
fn match_intent(
    transfer: &TokenTransfer,
    intent: &PaymentIntent,
    authority: Address,
) -> Result<(), DenyReason> {
    if transfer.source != intent.source_token_account {
        return Err(DenyReason::SourceMismatch);
    }
    if transfer.destination != intent.destination_token_account {
        return Err(DenyReason::DestinationMismatch);
    }
    if transfer.authority != authority {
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
