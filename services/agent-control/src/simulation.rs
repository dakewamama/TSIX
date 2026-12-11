//! Simulate stage of pre-signature inspection (AC-05).
//!
//! Once the pure inspector allows a transaction, it is simulated over RPC and the source and
//! destination token accounts are checked against the single transfer the inspector decoded.
//! Pre-state comes from the same `simulateTransaction` response as the post-state
//! (`preTokenBalances` and `preBalances`), so both sides come from one run on one bank and no
//! write can land between them. [`check`] is pure; [`Simulator`] is the RPC seam.
//!
//! The source must lose exactly the transfer amount and the destination must gain exactly the
//! transfer amount, for SPL Token and Token-2022 alike. A Token-2022 transfer fee credits the
//! destination less than the amount, so it denies: the net received amount is measured from the
//! balance delta and must equal the declared payment.

#[cfg(test)]
pub(crate) mod tests;

use std::{future::Future, sync::Arc};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;

use crate::{
    budget::{MirrorBudget, Unavailable},
    inspection::{Address, Message, TokenTransfer, TOKEN_2022_PROGRAM, TOKEN_PROGRAM},
    inspections::parse_amount,
    policy_mirror::RpcPolicySource,
    request_auth::decode_base58,
};

/// Runs `simulateTransaction` for a wire transaction.
pub trait Simulator: Send + Sync + 'static {
    /// The result `value` of simulating `wire`, carrying the post-simulation state of `accounts`.
    fn simulate(
        &self,
        wire: &[u8],
        accounts: [Address; 2],
    ) -> impl Future<Output = Result<Value, Unavailable>> + Send;
}

/// `None` is a service without a configured RPC source; every simulation is unavailable.
impl<S: Simulator> Simulator for Option<S> {
    async fn simulate(&self, wire: &[u8], accounts: [Address; 2]) -> Result<Value, Unavailable> {
        match self {
            Some(simulator) => simulator.simulate(wire, accounts).await,
            None => Err(Unavailable),
        }
    }
}

impl<S: Simulator> Simulator for Arc<S> {
    async fn simulate(&self, wire: &[u8], accounts: [Address; 2]) -> Result<Value, Unavailable> {
        (**self).simulate(wire, accounts).await
    }
}

impl<S: Simulator> Simulator for MirrorBudget<S> {
    async fn simulate(&self, wire: &[u8], accounts: [Address; 2]) -> Result<Value, Unavailable> {
        self.source().simulate(wire, accounts).await
    }
}

impl Simulator for RpcPolicySource {
    async fn simulate(&self, wire: &[u8], accounts: [Address; 2]) -> Result<Value, Unavailable> {
        self.simulate_transaction(wire, accounts)
            .await
            .map_err(|error| {
                eprintln!("transaction simulation RPC failed: {error}");
                Unavailable
            })
    }
}

/// The transfer the inspector allowed and the message positions of its token accounts, which
/// index `preTokenBalances` and `preBalances`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expected {
    pub transfer: TokenTransfer,
    pub source_index: usize,
    pub destination_index: usize,
}

impl Expected {
    /// `None` when an account of the transfer is not a static key of `message`.
    pub fn new(message: &Message, transfer: TokenTransfer) -> Option<Self> {
        let index = |address| message.account_keys.iter().position(|key| *key == address);
        Some(Self {
            source_index: index(transfer.source)?,
            destination_index: index(transfer.destination)?,
            transfer,
        })
    }

    /// The accounts whose post-simulation state the request asks for, in this order.
    pub fn accounts(&self) -> [Address; 2] {
        [self.transfer.source, self.transfer.destination]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimulationDenial {
    /// Simulation returned an error. `instruction` is the failing top-level instruction, when the
    /// error names one; `error` is the runtime error name in snake case, or `custom_<code>` for a
    /// program's custom error. Logs are never carried.
    Failed {
        instruction: Option<usize>,
        error: String,
    },
    /// The source or destination has no pre-simulation token balance or no post-simulation state.
    AccountMissing,
    /// The source or destination data is not a token account of a token program.
    AccountUndecodable,
    /// The mint, owner, owning program or lamports of the source or destination differ from the
    /// transfer or from the pre-simulation state, or the account is no longer initialized.
    AccountChanged,
    /// The source did not lose exactly the transfer amount.
    SourceDeltaMismatch,
    /// The destination did not gain exactly the transfer amount.
    DestinationDeltaMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rejection {
    Deny(SimulationDenial),
    /// The response lacks the fields of a successful `simulateTransaction` result with balances,
    /// so the RPC cannot vouch for the transaction.
    MalformedResponse,
}

impl From<SimulationDenial> for Rejection {
    fn from(denial: SimulationDenial) -> Self {
        Self::Deny(denial)
    }
}

/// One token account's state on one side of the simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TokenState {
    mint: Address,
    owner: Address,
    program: Address,
    amount: u64,
    lamports: u64,
    initialized: bool,
}

/// Checks a `simulateTransaction` result `value` against the transfer the inspector allowed.
pub fn check(value: &Value, expected: &Expected) -> Result<(), Rejection> {
    let err = value.get("err").ok_or(Rejection::MalformedResponse)?;
    if !err.is_null() {
        let (instruction, error) = error_kind(err);
        return Err(SimulationDenial::Failed { instruction, error }.into());
    }
    let [source_post, destination_post] = match value
        .get("accounts")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        Some([source, destination]) => [source, destination],
        _ => return Err(Rejection::MalformedResponse),
    };
    let pre_tokens = value
        .get("preTokenBalances")
        .and_then(Value::as_array)
        .ok_or(Rejection::MalformedResponse)?;
    let pre_lamports = value
        .get("preBalances")
        .and_then(Value::as_array)
        .ok_or(Rejection::MalformedResponse)?;

    let source = (
        pre_state(expected.source_index, pre_tokens, pre_lamports)?,
        post_state(source_post)?,
    );
    let destination = (
        pre_state(expected.destination_index, pre_tokens, pre_lamports)?,
        post_state(destination_post)?,
    );
    let transfer = &expected.transfer;
    for (pre, post) in [source, destination] {
        let unchanged = pre.mint == transfer.mint
            && post.mint == transfer.mint
            && pre.program == transfer.token_program
            && post.program == transfer.token_program
            && pre.owner == post.owner
            && pre.lamports == post.lamports
            && post.initialized;
        if !unchanged {
            return Err(SimulationDenial::AccountChanged.into());
        }
    }
    if source.0.amount.checked_sub(transfer.amount) != Some(source.1.amount) {
        return Err(SimulationDenial::SourceDeltaMismatch.into());
    }
    if destination.0.amount.checked_add(transfer.amount) != Some(destination.1.amount) {
        return Err(SimulationDenial::DestinationDeltaMismatch.into());
    }
    Ok(())
}

fn address(value: Option<&Value>) -> Option<Address> {
    value
        .and_then(Value::as_str)
        .and_then(decode_base58::<32>)
        .map(Address)
}

/// The pre-simulation state of the account at `index`, from its single `preTokenBalances` entry
/// and its `preBalances` lamports. Token balances carry no account state, so `initialized` holds:
/// the token program rejects a transfer that touches an uninitialized account.
fn pre_state(
    index: usize,
    pre_tokens: &[Value],
    pre_lamports: &[Value],
) -> Result<TokenState, Rejection> {
    let lamports = pre_lamports
        .get(index)
        .and_then(Value::as_u64)
        .ok_or(Rejection::MalformedResponse)?;
    let mut found = None;
    for entry in pre_tokens {
        let entry_index = entry
            .get("accountIndex")
            .and_then(Value::as_u64)
            .ok_or(Rejection::MalformedResponse)?;
        if usize::try_from(entry_index).ok() == Some(index) {
            if found.is_some() {
                return Err(Rejection::MalformedResponse);
            }
            found = Some(entry);
        }
    }
    let entry = found.ok_or(SimulationDenial::AccountMissing)?;
    let undecodable = || Rejection::Deny(SimulationDenial::AccountUndecodable);
    Ok(TokenState {
        mint: address(entry.get("mint")).ok_or_else(undecodable)?,
        owner: address(entry.get("owner")).ok_or_else(undecodable)?,
        program: address(entry.get("programId")).ok_or_else(undecodable)?,
        amount: entry
            .pointer("/uiTokenAmount/amount")
            .and_then(Value::as_str)
            .and_then(parse_amount)
            .ok_or_else(undecodable)?,
        lamports,
        initialized: true,
    })
}

/// The post-simulation state of one returned account. `null` is an account that does not exist.
fn post_state(account: &Value) -> Result<TokenState, Rejection> {
    if account.is_null() {
        return Err(SimulationDenial::AccountMissing.into());
    }
    let undecodable = || Rejection::Deny(SimulationDenial::AccountUndecodable);
    let program = address(account.get("owner")).ok_or_else(undecodable)?;
    let lamports = account
        .get("lamports")
        .and_then(Value::as_u64)
        .ok_or_else(undecodable)?;
    let data = match account
        .get("data")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        Some([Value::String(data), Value::String(encoding)]) if encoding == "base64" => {
            STANDARD.decode(data).map_err(|_| undecodable())?
        }
        _ => return Err(undecodable()),
    };
    decode_token_account(&data, program, lamports).ok_or_else(undecodable)
}

const TOKEN_ACCOUNT_LEN: usize = 165;
/// Token-2022 `AccountType::Account`, the byte after the base layout of an account with extensions.
const TOKEN_2022_ACCOUNT_TYPE: u8 = 2;
const STATE_INITIALIZED: u8 = 1;
const STATE_FROZEN: u8 = 2;

/// Decodes the SPL Token account layout: mint, owner, amount, then the state byte at offset 108.
/// Longer data is accepted only for Token-2022 with the account type byte set.
fn decode_token_account(data: &[u8], program: Address, lamports: u64) -> Option<TokenState> {
    if program != TOKEN_PROGRAM && program != TOKEN_2022_PROGRAM {
        return None;
    }
    let extended = data.len() > TOKEN_ACCOUNT_LEN;
    if data.len() < TOKEN_ACCOUNT_LEN
        || (extended
            && (program != TOKEN_2022_PROGRAM
                || data.get(TOKEN_ACCOUNT_LEN) != Some(&TOKEN_2022_ACCOUNT_TYPE)))
    {
        return None;
    }
    let initialized = match data[108] {
        STATE_INITIALIZED => true,
        STATE_FROZEN => false,
        _ => return None,
    };
    let key = |offset: usize| {
        let mut key = [0u8; 32];
        key.copy_from_slice(&data[offset..offset + 32]);
        Address(key)
    };
    let mut amount = [0u8; 8];
    amount.copy_from_slice(&data[64..72]);
    Some(TokenState {
        mint: key(0),
        owner: key(32),
        program,
        amount: u64::from_le_bytes(amount),
        lamports,
        initialized,
    })
}

/// The failing instruction and a short error name. Only variant names and custom codes are kept;
/// any text the RPC attaches is dropped.
fn error_kind(err: &Value) -> (Option<usize>, String) {
    if let Some([index, inner]) = err
        .get("InstructionError")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        let instruction = index.as_u64().and_then(|index| usize::try_from(index).ok());
        let custom = inner
            .get("Custom")
            .and_then(Value::as_u64)
            .filter(|_| inner.as_object().is_some_and(|map| map.len() == 1))
            .map(|code| format!("custom_{code}"));
        let error = custom.or_else(|| variant_name(inner));
        return (instruction, error.unwrap_or_else(|| "unknown".into()));
    }
    (None, variant_name(err).unwrap_or_else(|| "unknown".into()))
}

fn variant_name(value: &Value) -> Option<String> {
    match value {
        Value::String(name) => snake_case(name),
        Value::Object(map) if map.len() == 1 => map.keys().next().and_then(|name| snake_case(name)),
        _ => None,
    }
}

/// `InsufficientFundsForFee` becomes `insufficient_funds_for_fee`. Anything other than an ASCII
/// `PascalCase` name, or a result over 64 characters, is `None`.
fn snake_case(name: &str) -> Option<String> {
    if !name.starts_with(|c: char| c.is_ascii_uppercase())
        || !name.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return None;
    }
    let mut snake = String::with_capacity(name.len() * 2);
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            if !snake.is_empty() {
                snake.push('_');
            }
            snake.push(c.to_ascii_lowercase());
        } else {
            snake.push(c);
        }
    }
    (snake.len() <= 64).then_some(snake)
}
