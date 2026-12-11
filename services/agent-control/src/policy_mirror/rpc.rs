//! Production `PolicySource`: reads Swig accounts over Solana JSON-RPC at finalized commitment.

#[cfg(test)]
pub(crate) mod tests;

use std::{
    collections::HashMap,
    fmt,
    net::IpAddr,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use base64::Engine;
use reqwest::{Client, Url};
use serde_json::{json, Value};

use super::{
    swig_account::{decode_role, RoleBinding, SwigDecodeError},
    AccountSnapshot, Commitment, PolicySource, PolicyState, Slot, SourceError, WatermarkSource,
};
use crate::{inspection::Address, swig::SWIG_PROGRAM_ID};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 1 << 20;

pub(crate) const DEVNET_GENESIS_HASH: &str = "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG";
pub(crate) const MAINNET_GENESIS_HASH: &str = "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";

/// The cluster an RPC endpoint proved it serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cluster {
    Devnet,
    /// A test validator: an unknown genesis hash on a loopback host or with localnet allowed.
    Localnet,
}

/// Rejected RPC source configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RpcConfigError {
    InvalidUrl,
    /// TSIX never reads mainnet.
    MainnetUrl,
    Client,
    /// The endpoint's genesis hash is mainnet-beta's.
    MainnetCluster,
    /// The genesis hash is neither devnet's nor an allowed local validator's.
    UnknownCluster,
    /// `getGenesisHash` failed, so the cluster is unproven.
    GenesisUnreadable,
}

impl fmt::Display for RpcConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidUrl => "the Solana RPC URL must be an http or https URL",
            Self::MainnetUrl => "the Solana RPC URL points at mainnet, which TSIX never reads",
            Self::Client => "the Solana RPC client could not be built",
            Self::MainnetCluster => {
                "the Solana RPC endpoint serves mainnet-beta, which TSIX never reads"
            }
            Self::UnknownCluster => {
                "the Solana RPC endpoint is not devnet and localnet is not allowed for it"
            }
            Self::GenesisUnreadable => "the Solana RPC genesis hash could not be read",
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
    /// The response context slot is below the `minContextSlot` the request named.
    ContextBehind,
    Decode(SwigDecodeError),
}

impl RpcReadError {
    fn source_error(self) -> SourceError {
        match self {
            Self::Transport | Self::HttpStatus(_) | Self::Rpc(_) | Self::ContextBehind => {
                SourceError::Unreachable
            }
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
            Self::ContextBehind => {
                f.write_str("Solana RPC answered from a slot below the requested minimum")
            }
            Self::Decode(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RpcReadError {}

/// Checks an RPC URL. TSIX reads devnet and localnet only, so any URL naming mainnet is refused.
/// This is a first filter; [`RpcPolicySource::connect`] then proves the cluster by genesis hash.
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

fn is_loopback(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn classify(genesis: &str, local_allowed: bool) -> Result<Cluster, RpcConfigError> {
    match genesis {
        DEVNET_GENESIS_HASH => Ok(Cluster::Devnet),
        MAINNET_GENESIS_HASH => Err(RpcConfigError::MainnetCluster),
        _ if local_allowed => Ok(Cluster::Localnet),
        _ => Err(RpcConfigError::UnknownCluster),
    }
}

/// Reads each bound Swig account and decodes the agent's role in it. Each account maps to one
/// role, because the mirror holds one policy per account.
pub struct RpcPolicySource {
    client: Client,
    url: Url,
    roles: HashMap<Address, RoleBinding>,
    min_context_slot: AtomicU64,
}

impl RpcPolicySource {
    /// Builds the source and proves the endpoint is devnet, or a local validator when the URL is
    /// a loopback host or `allow_localnet` is set. Mainnet-beta and unknown clusters are refused.
    pub async fn connect(
        url: Url,
        roles: HashMap<Address, RoleBinding>,
        allow_localnet: bool,
    ) -> Result<(Self, Cluster), RpcConfigError> {
        let source = Self::new(url, roles)?;
        let cluster = source.cluster(allow_localnet).await?;
        Ok((source, cluster))
    }

    /// Unchecked constructor; production code goes through [`Self::connect`].
    pub(crate) fn new(
        url: Url,
        roles: HashMap<Address, RoleBinding>,
    ) -> Result<Self, RpcConfigError> {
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

    async fn cluster(&self, allow_localnet: bool) -> Result<Cluster, RpcConfigError> {
        let genesis = self
            .call("getGenesisHash", json!([]))
            .await
            .map_err(|_| RpcConfigError::GenesisUnreadable)?;
        let genesis = genesis.as_str().ok_or(RpcConfigError::GenesisUnreadable)?;
        classify(genesis, allow_localnet || is_loopback(&self.url))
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

    /// The last observed finalized slot, read first when none has been observed yet.
    async fn min_slot(&self) -> Result<u64, RpcReadError> {
        match self.min_context_slot.load(Ordering::Relaxed) {
            0 => Ok(self.latest_finalized_slot().await?.0),
            min => Ok(min),
        }
    }

    /// Simulates `wire` at finalized commitment, like account reads, with the same
    /// `minContextSlot`. Signatures are not verified and the blockhash is replaced with the bank's,
    /// so an unsigned transaction simulates. Returns the result `value`, which carries the
    /// post-simulation state of `accounts` in base64 and the pre-simulation balances, all from one
    /// run on one bank.
    pub async fn simulate_transaction(
        &self,
        wire: &[u8],
        accounts: [Address; 2],
    ) -> Result<Value, RpcReadError> {
        let min = self.min_slot().await?;
        let config = json!({
            "commitment": "finalized",
            "encoding": "base64",
            "sigVerify": false,
            "replaceRecentBlockhash": true,
            "minContextSlot": min,
            "accounts": {
                "encoding": "base64",
                "addresses": accounts.map(|account| bs58::encode(account.0).into_string()),
            },
        });
        let wire = base64::engine::general_purpose::STANDARD.encode(wire);
        let mut result = self
            .call("simulateTransaction", json!([wire, config]))
            .await?;
        let slot = result
            .pointer("/context/slot")
            .and_then(Value::as_u64)
            .ok_or(RpcReadError::MalformedResponse)?;
        if slot < min {
            return Err(RpcReadError::ContextBehind);
        }
        result
            .get_mut("value")
            .map(Value::take)
            .filter(Value::is_object)
            .ok_or(RpcReadError::MalformedResponse)
    }

    /// Reads `account` at finalized commitment. The snapshot slot is the response context slot,
    /// which must reach the last observed finalized slot; with none observed yet, one is read
    /// first, so every account read carries a `minContextSlot`.
    pub async fn read(&self, account: Address) -> Result<AccountSnapshot, RpcReadError> {
        let binding = *self
            .roles
            .get(&account)
            .ok_or(RpcReadError::UnboundAccount)?;
        let min = self.min_slot().await?;
        let config =
            json!({"commitment": "finalized", "encoding": "base64", "minContextSlot": min});
        let address = bs58::encode(account.0).into_string();
        let result = self
            .call("getAccountInfo", json!([address, config]))
            .await?;
        let slot = result
            .pointer("/context/slot")
            .and_then(Value::as_u64)
            .ok_or(RpcReadError::MalformedResponse)?;
        if slot < min {
            return Err(RpcReadError::ContextBehind);
        }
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
            decode_role(&data, binding, Slot(slot)).map_err(RpcReadError::Decode)?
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
