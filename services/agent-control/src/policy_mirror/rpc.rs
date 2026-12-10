//! Production `PolicySource`: reads Swig accounts over Solana JSON-RPC at finalized commitment.

#[cfg(test)]
pub(crate) mod tests;

use std::{
    collections::HashMap,
    fmt,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use base64::Engine;
use reqwest::{Client, Url};
use serde_json::{json, Value};

use super::{
    swig_account::{decode_role, SwigDecodeError},
    AccountSnapshot, Commitment, PolicySource, PolicyState, Slot, SourceError, WatermarkSource,
};
use crate::{inspection::Address, swig::SWIG_PROGRAM_ID};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 1 << 20;

/// Rejected RPC source configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RpcConfigError {
    InvalidUrl,
    /// TSIX never reads mainnet.
    MainnetUrl,
    Client,
}

impl fmt::Display for RpcConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidUrl => "the Solana RPC URL must be an http or https URL",
            Self::MainnetUrl => "the Solana RPC URL points at mainnet, which TSIX never reads",
            Self::Client => "the Solana RPC client could not be built",
        })
    }
}

impl std::error::Error for RpcConfigError {}

/// Why one RPC read produced no snapshot. Transport failures are `Unreachable`; anything the
/// service cannot interpret is `Undecodable`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RpcReadError {
    Transport,
    HttpStatus(u16),
    ResponseTooLarge,
    Rpc(i64),
    MalformedResponse,
    /// The account is not one of the configured Swig bindings.
    UnboundAccount,
    /// The account exists but is not owned by the Swig program.
    WrongOwner,
    Decode(SwigDecodeError),
}

impl RpcReadError {
    fn source_error(self) -> SourceError {
        match self {
            Self::Transport | Self::HttpStatus(_) | Self::Rpc(_) => SourceError::Unreachable,
            Self::ResponseTooLarge
            | Self::MalformedResponse
            | Self::UnboundAccount
            | Self::WrongOwner
            | Self::Decode(_) => SourceError::Undecodable,
        }
    }
}

impl fmt::Display for RpcReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport => f.write_str("Solana RPC request failed"),
            Self::HttpStatus(status) => write!(f, "Solana RPC answered HTTP {status}"),
            Self::ResponseTooLarge => f.write_str("Solana RPC response is too large"),
            Self::Rpc(code) => write!(f, "Solana RPC returned error {code}"),
            Self::MalformedResponse => f.write_str("Solana RPC response is malformed"),
            Self::UnboundAccount => f.write_str("account is not a configured Swig binding"),
            Self::WrongOwner => f.write_str("account is not owned by the Swig program"),
            Self::Decode(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RpcReadError {}

/// Checks an RPC URL. TSIX reads devnet and localnet only, so any URL naming mainnet is refused.
pub fn rpc_url(text: &str) -> Result<Url, RpcConfigError> {
    if text.to_ascii_lowercase().contains("mainnet") {
        return Err(RpcConfigError::MainnetUrl);
    }
    let url = Url::parse(text).map_err(|_| RpcConfigError::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(RpcConfigError::InvalidUrl);
    }
    Ok(url)
}

/// Reads each bound Swig account and decodes the agent's role in it. Each account maps to one
/// role, because the mirror holds one policy per account.
pub struct RpcPolicySource {
    client: Client,
    url: Url,
    roles: HashMap<Address, u32>,
    min_context_slot: AtomicU64,
}

impl RpcPolicySource {
    pub fn new(url: Url, roles: HashMap<Address, u32>) -> Result<Self, RpcConfigError> {
        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| RpcConfigError::Client)?;
        Ok(Self {
            client,
            url,
            roles,
            min_context_slot: AtomicU64::new(0),
        })
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, RpcReadError> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut response = self
            .client
            .post(self.url.clone())
            .json(&body)
            .send()
            .await
            .map_err(|_| RpcReadError::Transport)?;
        if !response.status().is_success() {
            return Err(RpcReadError::HttpStatus(response.status().as_u16()));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| RpcReadError::Transport)?
        {
            if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(RpcReadError::ResponseTooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut reply: Value =
            serde_json::from_slice(&bytes).map_err(|_| RpcReadError::MalformedResponse)?;
        if let Some(error) = reply.get("error") {
            let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
            return Err(RpcReadError::Rpc(code));
        }
        reply
            .get_mut("result")
            .map(Value::take)
            .ok_or(RpcReadError::MalformedResponse)
    }

    /// The latest finalized slot. Later account reads require at least this slot.
    pub async fn latest_finalized_slot(&self) -> Result<Slot, RpcReadError> {
        let slot = self
            .call("getSlot", json!([{"commitment": "finalized"}]))
            .await?
            .as_u64()
            .ok_or(RpcReadError::MalformedResponse)?;
        self.min_context_slot.fetch_max(slot, Ordering::Relaxed);
        Ok(Slot(slot))
    }

    /// Reads `account` at finalized commitment. The snapshot slot is the response context slot.
    pub async fn read(&self, account: Address) -> Result<AccountSnapshot, RpcReadError> {
        let role_id = *self
            .roles
            .get(&account)
            .ok_or(RpcReadError::UnboundAccount)?;
        let mut config = json!({"commitment": "finalized", "encoding": "base64"});
        let min = self.min_context_slot.load(Ordering::Relaxed);
        if min > 0 {
            config["minContextSlot"] = json!(min);
        }
        let address = bs58::encode(account.0).into_string();
        let result = self
            .call("getAccountInfo", json!([address, config]))
            .await?;
        let slot = result
            .pointer("/context/slot")
            .and_then(Value::as_u64)
            .ok_or(RpcReadError::MalformedResponse)?;
        let value = result.get("value").ok_or(RpcReadError::MalformedResponse)?;
        let state = if value.is_null() {
            PolicyState::Closed
        } else {
            if value.get("owner").and_then(Value::as_str)
                != Some(SWIG_PROGRAM_ID.to_base58().as_str())
            {
                return Err(RpcReadError::WrongOwner);
            }
            let data = match value
                .get("data")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
            {
                Some([Value::String(data), Value::String(encoding)]) if encoding == "base64" => {
                    base64::engine::general_purpose::STANDARD
                        .decode(data)
                        .map_err(|_| RpcReadError::MalformedResponse)?
                }
                _ => return Err(RpcReadError::MalformedResponse),
            };
            decode_role(&data, role_id, Slot(slot)).map_err(RpcReadError::Decode)?
        };
        Ok(AccountSnapshot {
            account,
            slot: Slot(slot),
            commitment: Commitment::Finalized,
            state,
        })
    }
}

impl WatermarkSource for RpcPolicySource {
    async fn finalized_slot(&self) -> Result<Slot, SourceError> {
        self.latest_finalized_slot().await.map_err(|error| {
            eprintln!("policy mirror RPC slot read failed: {error}");
            error.source_error()
        })
    }
}

impl PolicySource for RpcPolicySource {
    async fn read_finalized(&self, account: Address) -> Result<AccountSnapshot, SourceError> {
        self.read(account).await.map_err(|error| {
            eprintln!("policy mirror RPC read failed: {error}");
            error.source_error()
        })
    }
}
