use std::{
    fmt::{self, Write},
    future::Future,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::http::{header::CONTENT_TYPE, HeaderMap, HeaderValue};
use ed25519_dalek::{Signature, VerifyingKey};
use turnkey_client::{
    generated::{
        immutable::common::v1::TransactionType,
        services::coordinator::public::v1::{GetOrganizationConfigsRequest, GetWhoamiRequest},
        SignTransactionIntentV2,
    },
    RetryConfig, TurnkeyClient, TurnkeyClientBuilder, TurnkeyClientError, TurnkeyP256ApiKey,
};

const MAX_PACKET_SIZE: usize = 1232;
const SIGNATURE_SIZE: usize = 64;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignerError {
    InvalidConfiguration,
    UnexpectedIdentity,
    InvalidTransaction,
    Rejected,
    RequiresApproval,
    Unresolved,
    InvalidResponse,
}

impl fmt::Display for SignerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidConfiguration => "invalid signer configuration",
            Self::UnexpectedIdentity => "Turnkey credential is not a verified non-root user",
            Self::InvalidTransaction => "invalid Solana transaction or signing account",
            Self::Rejected => "Turnkey rejected the signing request",
            Self::RequiresApproval => "Turnkey requires approval for the signing request",
            Self::Unresolved => "Turnkey signing outcome is unresolved",
            Self::InvalidResponse => "Turnkey returned an invalid signed transaction",
        })
    }
}

impl std::error::Error for SignerError {}

pub struct SignedTransaction {
    pub transaction: Vec<u8>,
    pub activity_id: String,
}

pub trait Signer: Send + Sync {
    fn sign(
        &self,
        transaction: &[u8],
    ) -> impl Future<Output = Result<SignedTransaction, SignerError>> + Send;
}

/// A credential bound to a provisioned, non-root Turnkey user and wallet.
pub struct TurnkeySigner {
    client: TurnkeyClient<TurnkeyP256ApiKey>,
    suborganization_id: String,
    wallet_address: String,
    wallet_key: VerifyingKey,
}

impl TurnkeySigner {
    pub async fn connect(
        suborganization_id: String,
        user_id: &str,
        wallet_address: String,
        api_key_hex: &str,
    ) -> Result<Self, SignerError> {
        let mut wallet_bytes = [0; 32];
        if suborganization_id.is_empty()
            || user_id.is_empty()
            || !(32..=44).contains(&wallet_address.len())
            || bs58::decode(&wallet_address).onto(&mut wallet_bytes).ok() != Some(32)
        {
            return Err(SignerError::InvalidConfiguration);
        }
        let wallet_key = VerifyingKey::from_bytes(&wallet_bytes)
            .map_err(|_| SignerError::InvalidConfiguration)?;
        let api_key = TurnkeyP256ApiKey::from_strings(api_key_hex, None)
            .map_err(|_| SignerError::InvalidConfiguration)?;
        let client = client_builder(api_key)
            .build()
            .map_err(|_| SignerError::InvalidConfiguration)?;
        verify_non_root(&client, &suborganization_id, user_id).await?;
        Ok(Self {
            client,
            suborganization_id,
            wallet_address,
            wallet_key,
        })
    }
}

async fn verify_non_root(
    client: &TurnkeyClient<TurnkeyP256ApiKey>,
    suborganization_id: &str,
    user_id: &str,
) -> Result<(), SignerError> {
    let identity = client
        .get_whoami(GetWhoamiRequest {
            organization_id: suborganization_id.to_owned(),
        })
        .await
        .map_err(|_| SignerError::UnexpectedIdentity)?;
    if identity.organization_id != suborganization_id || identity.user_id != user_id {
        return Err(SignerError::UnexpectedIdentity);
    }
    let quorum = client
        .get_organization_configs(GetOrganizationConfigsRequest {
            organization_id: suborganization_id.to_owned(),
        })
        .await
        .map_err(|_| SignerError::UnexpectedIdentity)?
        .configs
        .and_then(|configs| configs.quorum)
        .ok_or(SignerError::UnexpectedIdentity)?;
    if quorum.threshold <= 0
        || quorum.threshold as usize > quorum.user_ids.len()
        || quorum
            .user_ids
            .iter()
            .any(|id| id.is_empty() || id == user_id)
    {
        return Err(SignerError::UnexpectedIdentity);
    }
    Ok(())
}

fn client_builder(api_key: TurnkeyP256ApiKey) -> TurnkeyClientBuilder<TurnkeyP256ApiKey> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    TurnkeyClient::builder()
        .api_key(api_key)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .retry_config(RetryConfig::none())
        .with_reqwest_builder(|builder| builder.default_headers(headers))
}

impl Signer for TurnkeySigner {
    async fn sign(&self, transaction: &[u8]) -> Result<SignedTransaction, SignerError> {
        let (message_start, signature_start) =
            signer_offsets(transaction, &self.wallet_key).ok_or(SignerError::InvalidTransaction)?;
        let unsigned_transaction = encode_hex(transaction);
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| SignerError::Unresolved)?
            .as_millis();
        let response = self
            .client
            .sign_transaction(
                self.suborganization_id.clone(),
                timestamp_ms,
                SignTransactionIntentV2 {
                    sign_with: self.wallet_address.clone(),
                    unsigned_transaction,
                    r#type: TransactionType::Solana,
                },
            )
            .await
            .map_err(signing_error)?;
        let hex = response.result.signed_transaction.as_bytes();
        if hex.len() != transaction.len() * 2
            || !hex.iter().all(u8::is_ascii_hexdigit)
            || response.activity_id.is_empty()
        {
            return Err(SignerError::InvalidResponse);
        }
        let signed = hex
            .chunks_exact(2)
            .map(|pair| {
                std::str::from_utf8(pair)
                    .ok()
                    .and_then(|text| u8::from_str_radix(text, 16).ok())
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(SignerError::InvalidResponse)?;
        verify_signature(
            transaction,
            &signed,
            message_start,
            signature_start,
            &self.wallet_key,
        )?;
        Ok(SignedTransaction {
            transaction: signed,
            activity_id: response.activity_id,
        })
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn signing_error(error: TurnkeyClientError) -> SignerError {
    match error {
        TurnkeyClientError::UnexpectedHttpStatus(403, _) => SignerError::Rejected,
        TurnkeyClientError::UnexpectedActivityStatus(status)
            if status == "ACTIVITY_STATUS_REJECTED" =>
        {
            SignerError::Rejected
        }
        TurnkeyClientError::ActivityRequiresApproval(_) => SignerError::RequiresApproval,
        _ => SignerError::Unresolved,
    }
}

fn signer_offsets(transaction: &[u8], wallet: &VerifyingKey) -> Option<(usize, usize)> {
    // A 1232-byte packet cannot contain 128 signatures or 128 account keys.
    let signature_count = usize::from(*transaction.first()?);
    if transaction.len() > MAX_PACKET_SIZE || !(1..128).contains(&signature_count) {
        return None;
    }
    let message_start = 1 + signature_count * SIGNATURE_SIZE;
    let message = transaction.get(message_start..)?;
    let header_start = match *message.first()? {
        0x80 => 1,
        0..=0x7f => 0,
        _ => return None,
    };
    let required = usize::from(*message.get(header_start)?);
    let accounts = usize::from(*message.get(header_start + 3)?);
    if required != signature_count || !(required..128).contains(&accounts) {
        return None;
    }
    let keys_start = header_start + 4;
    let account_keys = message.get(keys_start..keys_start + accounts * 32)?;
    let signer_index = account_keys
        .chunks_exact(32)
        .take(required)
        .position(|key| key == wallet.as_bytes())?;
    let signature_start = 1 + signer_index * SIGNATURE_SIZE;
    (transaction.get(signature_start..signature_start + SIGNATURE_SIZE)? == [0; SIGNATURE_SIZE])
        .then_some((message_start, signature_start))
}

fn verify_signature(
    original: &[u8],
    signed: &[u8],
    message_start: usize,
    signature_start: usize,
    key: &VerifyingKey,
) -> Result<(), SignerError> {
    let signature_end = signature_start + SIGNATURE_SIZE;
    if signed.len() != original.len()
        || original[..signature_start] != signed[..signature_start]
        || original[signature_end..] != signed[signature_end..]
    {
        return Err(SignerError::InvalidResponse);
    }
    let signature = Signature::from_slice(&signed[signature_start..signature_end])
        .map_err(|_| SignerError::InvalidResponse)?;
    key.verify_strict(&signed[message_start..], &signature)
        .map_err(|_| SignerError::InvalidResponse)
}
