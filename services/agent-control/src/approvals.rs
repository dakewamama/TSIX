use std::{
    collections::HashMap,
    fmt::{self, Write as _},
    future::Future,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Bytes,
    extract::{OriginalUri, Path, State},
    http::{HeaderMap, Method, StatusCode},
    routing::{get, post},
    Json, Router,
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use ed25519_dalek::{Signature, VerifyingKey};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx_core::{from_row::FromRow, query::query, query_as::query_as, row::Row};
use sqlx_postgres::{PgPool, PgRow};
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;

use crate::{
    execution::RequestAuthenticator,
    identity::valid_id,
    inspection::PaymentIntent,
    inspections::parse_amount,
    request_auth::decode_base58,
};

pub const APPROVAL_DOMAIN_SEPARATOR: &str = "tsix-approval-v1";
pub const MAGIC_LINK_DOMAIN_SEPARATOR: &str = "tsix-magic-link-v1";
pub const WEBHOOK_EVENT_APPROVAL_REQUESTED: &str = "approval.requested";
const MIN_SECRET_BYTES: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalError {
    InvalidTerms,
    InvalidOwnerKey,
    InvalidSignature,
    TermsMismatch,
    Expired,
    AlreadyUsed,
    Rejected,
    NotApproved,
    NotFound,
    AlreadyExists,
    InvalidMagicLink,
    StoreUnavailable,
}

impl ApprovalError {
    fn status_code(self) -> StatusCode {
        match self {
            Self::InvalidTerms | Self::InvalidOwnerKey => StatusCode::BAD_REQUEST,
            Self::InvalidSignature | Self::InvalidMagicLink => StatusCode::UNAUTHORIZED,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::AlreadyExists
            | Self::AlreadyUsed
            | Self::Rejected
            | Self::TermsMismatch
            | Self::NotApproved => StatusCode::CONFLICT,
            Self::Expired => StatusCode::GONE,
            Self::StoreUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

impl fmt::Display for ApprovalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidTerms => "invalid payment approval terms",
            Self::InvalidOwnerKey => "invalid owner verifying key",
            Self::InvalidSignature => "invalid owner Ed25519 signature",
            Self::TermsMismatch => "payment terms do not match approved terms",
            Self::Expired => "approval has expired",
            Self::AlreadyUsed => "approval has already been consumed",
            Self::Rejected => "approval was rejected",
            Self::NotApproved => "approval is still pending",
            Self::NotFound => "approval not found",
            Self::AlreadyExists => "approval already exists",
            Self::InvalidMagicLink => "invalid or tampered magic-link token",
            Self::StoreUnavailable => "approval store is unavailable",
        })
    }
}

impl std::error::Error for ApprovalError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Rejected,
    Expired,
    Consumed,
}

impl ApprovalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
            Self::Consumed => "consumed",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "approved" => Some(Self::Approved),
            "rejected" => Some(Self::Rejected),
            "expired" => Some(Self::Expired),
            "consumed" => Some(Self::Consumed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentTerms {
    pub organization_id: String,
    pub agent_id: String,
    pub approval_id: String,
    pub network: String,
    pub mint: String,
    pub amount: String,
    pub destination: String,
    pub payer: String,
    pub transaction_sha256: [u8; 32],
    pub expires_at: u64,
}

impl PaymentTerms {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "helper for execution integration and tests")
    )]
    pub fn from_wire_and_intent(
        organization_id: impl Into<String>,
        agent_id: impl Into<String>,
        approval_id: impl Into<String>,
        network: impl Into<String>,
        wire: &[u8],
        intent: &PaymentIntent,
        expires_at: u64,
    ) -> Result<Self, ApprovalError> {
        let terms = Self {
            organization_id: organization_id.into(),
            agent_id: agent_id.into(),
            approval_id: approval_id.into(),
            network: network.into(),
            mint: bs58::encode(intent.mint.0).into_string(),
            amount: intent.amount.to_string(),
            destination: bs58::encode(intent.destination_token_account.0).into_string(),
            payer: bs58::encode(intent.payer.0).into_string(),
            transaction_sha256: Sha256::digest(wire).into(),
            expires_at,
        };
        terms.validate()?;
        Ok(terms)
    }

    pub fn validate(&self) -> Result<(), ApprovalError> {
        if !valid_id(&self.organization_id)
            || !valid_id(&self.agent_id)
            || !valid_id(&self.approval_id)
            || !matches!(
                self.network.as_str(),
                "solana-devnet" | "solana-localnet" | "solana-mainnet"
            )
            || decode_base58::<32>(&self.mint).is_none()
            || parse_amount(&self.amount).is_none()
            || decode_base58::<32>(&self.destination).is_none()
            || decode_base58::<32>(&self.payer).is_none()
            || self.expires_at == 0
            || i64::try_from(self.expires_at).is_err()
        {
            return Err(ApprovalError::InvalidTerms);
        }
        Ok(())
    }

    pub fn canonical_message(&self) -> Vec<u8> {
        let tx_hex = encode_hex(&self.transaction_sha256);
        format!(
            "{APPROVAL_DOMAIN_SEPARATOR}\n\
             organization_id={}\n\
             agent_id={}\n\
             approval_id={}\n\
             network={}\n\
             mint={}\n\
             amount={}\n\
             destination={}\n\
             payer={}\n\
             transaction_sha256={tx_hex}\n\
             expires_at={}",
            self.organization_id,
            self.agent_id,
            self.approval_id,
            self.network,
            self.mint,
            self.amount,
            self.destination,
            self.payer,
            self.expires_at,
        )
        .into_bytes()
    }

    pub fn terms_digest(&self) -> [u8; 32] {
        Sha256::digest(self.canonical_message()).into()
    }
}

pub fn verify_owner_signature(
    owner_pubkey: &[u8; 32],
    terms: &PaymentTerms,
    signature_bytes: &[u8; 64],
) -> Result<(), ApprovalError> {
    let key = VerifyingKey::from_bytes(owner_pubkey).map_err(|_| ApprovalError::InvalidOwnerKey)?;
    let signature = Signature::from_bytes(signature_bytes);
    key.verify_strict(&terms.canonical_message(), &signature)
        .map_err(|_| ApprovalError::InvalidSignature)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRecord {
    pub terms: PaymentTerms,
    pub terms_digest: [u8; 32],
    pub owner_pubkey: [u8; 32],
    pub status: ApprovalStatus,
    pub owner_signature: Option<[u8; 64]>,
    pub magic_link_nonce: Option<String>,
    pub magic_link_consumed: bool,
    pub decided_at: Option<u64>,
    pub consumed_at: Option<u64>,
}

impl ApprovalRecord {
    pub fn new_pending(
        terms: PaymentTerms,
        owner_pubkey: [u8; 32],
        magic_link_nonce: Option<String>,
    ) -> Result<Self, ApprovalError> {
        terms.validate()?;
        VerifyingKey::from_bytes(&owner_pubkey).map_err(|_| ApprovalError::InvalidOwnerKey)?;
        let terms_digest = terms.terms_digest();
        Ok(Self {
            terms,
            terms_digest,
            owner_pubkey,
            status: ApprovalStatus::Pending,
            owner_signature: None,
            magic_link_nonce,
            magic_link_consumed: false,
            decided_at: None,
            consumed_at: None,
        })
    }
}

pub trait ApprovalStore: Send + Sync + 'static {
    fn create(
        &self,
        record: &ApprovalRecord,
    ) -> impl Future<Output = Result<(), ApprovalError>> + Send;

    fn get(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
    ) -> impl Future<Output = Result<Option<ApprovalRecord>, ApprovalError>> + Send;

    #[allow(clippy::too_many_arguments)]
    fn record_decision(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
        status: ApprovalStatus,
        owner_signature: Option<[u8; 64]>,
        decided_at: u64,
        consume_magic_link: bool,
    ) -> impl Future<Output = Result<ApprovalRecord, ApprovalError>> + Send;

    fn consume_approved(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
        expected_terms_digest: [u8; 32],
        now: u64,
    ) -> impl Future<Output = Result<ApprovalRecord, ApprovalError>> + Send;

    fn mark_expired(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
    ) -> impl Future<Output = Result<(), ApprovalError>> + Send;
}

impl<S: ApprovalStore> ApprovalStore for Arc<S> {
    async fn create(&self, record: &ApprovalRecord) -> Result<(), ApprovalError> {
        (**self).create(record).await
    }

    async fn get(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
    ) -> Result<Option<ApprovalRecord>, ApprovalError> {
        (**self).get(organization_id, agent_id, approval_id).await
    }

    async fn record_decision(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
        status: ApprovalStatus,
        owner_signature: Option<[u8; 64]>,
        decided_at: u64,
        consume_magic_link: bool,
    ) -> Result<ApprovalRecord, ApprovalError> {
        (**self)
            .record_decision(
                organization_id,
                agent_id,
                approval_id,
                status,
                owner_signature,
                decided_at,
                consume_magic_link,
            )
            .await
    }

    async fn consume_approved(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
        expected_terms_digest: [u8; 32],
        now: u64,
    ) -> Result<ApprovalRecord, ApprovalError> {
        (**self)
            .consume_approved(
                organization_id,
                agent_id,
                approval_id,
                expected_terms_digest,
                now,
            )
            .await
    }

    async fn mark_expired(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
    ) -> Result<(), ApprovalError> {
        (**self)
            .mark_expired(organization_id, agent_id, approval_id)
            .await
    }
}

pub struct PgApprovalStore {
    db: PgPool,
}

impl PgApprovalStore {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}

struct StoredApprovalRow {
    organization_id: String,
    agent_id: String,
    approval_id: String,
    network: String,
    mint: String,
    amount: String,
    destination: String,
    payer: String,
    transaction_sha256: Vec<u8>,
    terms_digest: Vec<u8>,
    owner_pubkey: Vec<u8>,
    status: String,
    owner_signature: Option<Vec<u8>>,
    magic_link_nonce: Option<String>,
    magic_link_consumed: bool,
    expires_at: i64,
    decided_at: Option<i64>,
    consumed_at: Option<i64>,
}

impl<'r> FromRow<'r, PgRow> for StoredApprovalRow {
    fn from_row(row: &'r PgRow) -> Result<Self, sqlx_core::Error> {
        Ok(Self {
            organization_id: row.try_get(0)?,
            agent_id: row.try_get(1)?,
            approval_id: row.try_get(2)?,
            network: row.try_get(3)?,
            mint: row.try_get(4)?,
            amount: row.try_get(5)?,
            destination: row.try_get(6)?,
            payer: row.try_get(7)?,
            transaction_sha256: row.try_get(8)?,
            terms_digest: row.try_get(9)?,
            owner_pubkey: row.try_get(10)?,
            status: row.try_get(11)?,
            owner_signature: row.try_get(12)?,
            magic_link_nonce: row.try_get(13)?,
            magic_link_consumed: row.try_get(14)?,
            expires_at: row.try_get(15)?,
            decided_at: row.try_get(16)?,
            consumed_at: row.try_get(17)?,
        })
    }
}

fn record_from_row(row: StoredApprovalRow) -> Result<ApprovalRecord, ApprovalError> {
    let StoredApprovalRow {
        organization_id,
        agent_id,
        approval_id,
        network,
        mint,
        amount,
        destination,
        payer,
        transaction_sha256,
        terms_digest,
        owner_pubkey,
        status,
        owner_signature,
        magic_link_nonce,
        magic_link_consumed,
        expires_at,
        decided_at,
        consumed_at,
    } = row;
    let transaction_sha256: [u8; 32] = transaction_sha256
        .try_into()
        .map_err(|_| ApprovalError::StoreUnavailable)?;
    let terms_digest: [u8; 32] = terms_digest
        .try_into()
        .map_err(|_| ApprovalError::StoreUnavailable)?;
    let owner_pubkey: [u8; 32] = owner_pubkey
        .try_into()
        .map_err(|_| ApprovalError::StoreUnavailable)?;
    let status = ApprovalStatus::parse(&status).ok_or(ApprovalError::StoreUnavailable)?;
    let owner_signature = match owner_signature {
        Some(bytes) => Some(
            bytes
                .try_into()
                .map_err(|_| ApprovalError::StoreUnavailable)?,
        ),
        None => None,
    };
    let expires_at = u64::try_from(expires_at).map_err(|_| ApprovalError::StoreUnavailable)?;
    let decided_at = match decided_at {
        Some(v) => Some(u64::try_from(v).map_err(|_| ApprovalError::StoreUnavailable)?),
        None => None,
    };
    let consumed_at = match consumed_at {
        Some(v) => Some(u64::try_from(v).map_err(|_| ApprovalError::StoreUnavailable)?),
        None => None,
    };
    Ok(ApprovalRecord {
        terms: PaymentTerms {
            organization_id,
            agent_id,
            approval_id,
            network,
            mint,
            amount,
            destination,
            payer,
            transaction_sha256,
            expires_at,
        },
        terms_digest,
        owner_pubkey,
        status,
        owner_signature,
        magic_link_nonce,
        magic_link_consumed,
        decided_at,
        consumed_at,
    })
}

const SELECT_APPROVAL_COLUMNS: &str =
    "organization_id, agent_id, approval_id, network, mint, amount, destination, payer, \
     transaction_sha256, terms_digest, owner_pubkey, status, owner_signature, \
     magic_link_nonce, magic_link_consumed, expires_at, decided_at, consumed_at";

impl ApprovalStore for PgApprovalStore {
    async fn create(&self, record: &ApprovalRecord) -> Result<(), ApprovalError> {
        let expires_at =
            i64::try_from(record.terms.expires_at).map_err(|_| ApprovalError::InvalidTerms)?;
        let inserted = query(
            "INSERT INTO agent_control.approvals
              (organization_id, agent_id, approval_id, network, mint, amount, destination, payer,
               transaction_sha256, terms_digest, owner_pubkey, status, owner_signature,
               magic_link_nonce, magic_link_consumed, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
             ON CONFLICT (organization_id, agent_id, approval_id) DO NOTHING",
        )
        .bind(&record.terms.organization_id)
        .bind(&record.terms.agent_id)
        .bind(&record.terms.approval_id)
        .bind(&record.terms.network)
        .bind(&record.terms.mint)
        .bind(&record.terms.amount)
        .bind(&record.terms.destination)
        .bind(&record.terms.payer)
        .bind(record.terms.transaction_sha256.as_slice())
        .bind(record.terms_digest.as_slice())
        .bind(record.owner_pubkey.as_slice())
        .bind(record.status.as_str())
        .bind(record.owner_signature.as_ref().map(|s| s.as_slice()))
        .bind(&record.magic_link_nonce)
        .bind(record.magic_link_consumed)
        .bind(expires_at)
        .execute(&self.db)
        .await
        .map_err(|_| ApprovalError::StoreUnavailable)?;
        if inserted.rows_affected() == 1 {
            Ok(())
        } else {
            Err(ApprovalError::AlreadyExists)
        }
    }

    async fn get(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
    ) -> Result<Option<ApprovalRecord>, ApprovalError> {
        let sql = format!(
            "SELECT {SELECT_APPROVAL_COLUMNS}
             FROM agent_control.approvals
             WHERE organization_id = $1 AND agent_id = $2 AND approval_id = $3"
        );
        let row: Option<StoredApprovalRow> = query_as(&sql)
            .bind(organization_id)
            .bind(agent_id)
            .bind(approval_id)
            .fetch_optional(&self.db)
            .await
            .map_err(|_| ApprovalError::StoreUnavailable)?;
        row.map(record_from_row).transpose()
    }

    async fn record_decision(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
        status: ApprovalStatus,
        owner_signature: Option<[u8; 64]>,
        decided_at: u64,
        consume_magic_link: bool,
    ) -> Result<ApprovalRecord, ApprovalError> {
        let decided_at_i64 =
            i64::try_from(decided_at).map_err(|_| ApprovalError::InvalidTerms)?;
        let sql = format!(
            "UPDATE agent_control.approvals
             SET status = $4,
                 owner_signature = $5,
                 decided_at = $6,
                 magic_link_consumed = magic_link_consumed OR $7,
                 updated_at = now()
             WHERE organization_id = $1
               AND agent_id = $2
               AND approval_id = $3
               AND status = 'pending'
               AND expires_at > $6
             RETURNING {SELECT_APPROVAL_COLUMNS}"
        );
        let row: Option<StoredApprovalRow> = query_as(&sql)
            .bind(organization_id)
            .bind(agent_id)
            .bind(approval_id)
            .bind(status.as_str())
            .bind(owner_signature.as_ref().map(|s| s.as_slice()))
            .bind(decided_at_i64)
            .bind(consume_magic_link)
            .fetch_optional(&self.db)
            .await
            .map_err(|_| ApprovalError::StoreUnavailable)?;
        if let Some(row) = row {
            return record_from_row(row);
        }
        let Some(existing) = self.get(organization_id, agent_id, approval_id).await? else {
            return Err(ApprovalError::NotFound);
        };
        Err(decision_conflict_error(&existing, decided_at))
    }

    async fn consume_approved(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
        expected_terms_digest: [u8; 32],
        now: u64,
    ) -> Result<ApprovalRecord, ApprovalError> {
        let now_i64 = i64::try_from(now).map_err(|_| ApprovalError::InvalidTerms)?;
        let sql = format!(
            "UPDATE agent_control.approvals
             SET status = 'consumed',
                 consumed_at = $5,
                 updated_at = now()
             WHERE organization_id = $1
               AND agent_id = $2
               AND approval_id = $3
               AND status = 'approved'
               AND terms_digest = $4
               AND expires_at > $5
             RETURNING {SELECT_APPROVAL_COLUMNS}"
        );
        let row: Option<StoredApprovalRow> = query_as(&sql)
            .bind(organization_id)
            .bind(agent_id)
            .bind(approval_id)
            .bind(expected_terms_digest.as_slice())
            .bind(now_i64)
            .fetch_optional(&self.db)
            .await
            .map_err(|_| ApprovalError::StoreUnavailable)?;
        if let Some(row) = row {
            return record_from_row(row);
        }
        let Some(existing) = self.get(organization_id, agent_id, approval_id).await? else {
            return Err(ApprovalError::NotFound);
        };
        Err(consume_conflict_error(&existing, &expected_terms_digest, now))
    }

    async fn mark_expired(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
    ) -> Result<(), ApprovalError> {
        query(
            "UPDATE agent_control.approvals
             SET status = 'expired', updated_at = now()
             WHERE organization_id = $1
               AND agent_id = $2
               AND approval_id = $3
               AND status IN ('pending', 'approved')",
        )
        .bind(organization_id)
        .bind(agent_id)
        .bind(approval_id)
        .execute(&self.db)
        .await
        .map_err(|_| ApprovalError::StoreUnavailable)?;
        Ok(())
    }
}

fn decision_conflict_error(existing: &ApprovalRecord, now: u64) -> ApprovalError {
    match existing.status {
        ApprovalStatus::Consumed => ApprovalError::AlreadyUsed,
        ApprovalStatus::Rejected => ApprovalError::Rejected,
        ApprovalStatus::Expired => ApprovalError::Expired,
        ApprovalStatus::Approved => ApprovalError::AlreadyUsed,
        ApprovalStatus::Pending if now >= existing.terms.expires_at => ApprovalError::Expired,
        ApprovalStatus::Pending => ApprovalError::StoreUnavailable,
    }
}

fn consume_conflict_error(
    existing: &ApprovalRecord,
    expected_terms_digest: &[u8; 32],
    now: u64,
) -> ApprovalError {
    match existing.status {
        ApprovalStatus::Consumed => ApprovalError::AlreadyUsed,
        ApprovalStatus::Rejected => ApprovalError::Rejected,
        ApprovalStatus::Expired => ApprovalError::Expired,
        ApprovalStatus::Pending => {
            if now >= existing.terms.expires_at {
                ApprovalError::Expired
            } else {
                ApprovalError::NotApproved
            }
        }
        ApprovalStatus::Approved => {
            if !bool::from(existing.terms_digest.ct_eq(expected_terms_digest)) {
                ApprovalError::TermsMismatch
            } else if now >= existing.terms.expires_at {
                ApprovalError::Expired
            } else {
                ApprovalError::StoreUnavailable
            }
        }
    }
}

type ApprovalSlot = (String, String, String);

#[derive(Default)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "in-memory store for tests and local harnesses")
)]
pub struct InMemoryApprovalStore {
    entries: Mutex<HashMap<ApprovalSlot, ApprovalRecord>>,
}

impl ApprovalStore for InMemoryApprovalStore {
    async fn create(&self, record: &ApprovalRecord) -> Result<(), ApprovalError> {
        let mut guard = self.entries.lock().await;
        let key = (
            record.terms.organization_id.clone(),
            record.terms.agent_id.clone(),
            record.terms.approval_id.clone(),
        );
        if guard.contains_key(&key) {
            return Err(ApprovalError::AlreadyExists);
        }
        guard.insert(key, record.clone());
        Ok(())
    }

    async fn get(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
    ) -> Result<Option<ApprovalRecord>, ApprovalError> {
        let guard = self.entries.lock().await;
        Ok(guard
            .get(&(
                organization_id.to_owned(),
                agent_id.to_owned(),
                approval_id.to_owned(),
            ))
            .cloned())
    }

    async fn record_decision(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
        status: ApprovalStatus,
        owner_signature: Option<[u8; 64]>,
        decided_at: u64,
        consume_magic_link: bool,
    ) -> Result<ApprovalRecord, ApprovalError> {
        let mut guard = self.entries.lock().await;
        let key = (
            organization_id.to_owned(),
            agent_id.to_owned(),
            approval_id.to_owned(),
        );
        let Some(existing) = guard.get_mut(&key) else {
            return Err(ApprovalError::NotFound);
        };
        if existing.status != ApprovalStatus::Pending {
            return Err(decision_conflict_error(existing, decided_at));
        }
        if decided_at >= existing.terms.expires_at {
            existing.status = ApprovalStatus::Expired;
            return Err(ApprovalError::Expired);
        }
        existing.status = status;
        existing.owner_signature = owner_signature;
        existing.decided_at = Some(decided_at);
        if consume_magic_link {
            existing.magic_link_consumed = true;
        }
        Ok(existing.clone())
    }

    async fn consume_approved(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
        expected_terms_digest: [u8; 32],
        now: u64,
    ) -> Result<ApprovalRecord, ApprovalError> {
        let mut guard = self.entries.lock().await;
        let key = (
            organization_id.to_owned(),
            agent_id.to_owned(),
            approval_id.to_owned(),
        );
        let Some(existing) = guard.get_mut(&key) else {
            return Err(ApprovalError::NotFound);
        };
        if existing.status != ApprovalStatus::Approved {
            return Err(consume_conflict_error(existing, &expected_terms_digest, now));
        }
        if !bool::from(existing.terms_digest.ct_eq(&expected_terms_digest)) {
            return Err(ApprovalError::TermsMismatch);
        }
        if now >= existing.terms.expires_at {
            existing.status = ApprovalStatus::Expired;
            return Err(ApprovalError::Expired);
        }
        existing.status = ApprovalStatus::Consumed;
        existing.consumed_at = Some(now);
        Ok(existing.clone())
    }

    async fn mark_expired(
        &self,
        organization_id: &str,
        agent_id: &str,
        approval_id: &str,
    ) -> Result<(), ApprovalError> {
        let mut guard = self.entries.lock().await;
        let key = (
            organization_id.to_owned(),
            agent_id.to_owned(),
            approval_id.to_owned(),
        );
        if let Some(existing) = guard.get_mut(&key) {
            if matches!(
                existing.status,
                ApprovalStatus::Pending | ApprovalStatus::Approved
            ) {
                existing.status = ApprovalStatus::Expired;
            }
        }
        Ok(())
    }
}

/// Verifies an approval against exact payment terms and atomically consumes it for single-use
/// execution. Rejects any changed term, expired approval, invalid owner Ed25519 signature,
/// rejected approval, pending approval, or replayed/already-consumed approval.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "integration helper for execution pipeline and tests"
    )
)]
pub async fn verify_approval_for_execution<S: ApprovalStore>(
    store: &S,
    expected_terms: &PaymentTerms,
    now: u64,
) -> Result<ApprovalRecord, ApprovalError> {
    expected_terms.validate()?;
    let record = store
        .get(
            &expected_terms.organization_id,
            &expected_terms.agent_id,
            &expected_terms.approval_id,
        )
        .await?
        .ok_or(ApprovalError::NotFound)?;

    match record.status {
        ApprovalStatus::Consumed => return Err(ApprovalError::AlreadyUsed),
        ApprovalStatus::Rejected => return Err(ApprovalError::Rejected),
        ApprovalStatus::Expired => return Err(ApprovalError::Expired),
        ApprovalStatus::Pending => {
            if now >= record.terms.expires_at {
                let _ = store
                    .mark_expired(
                        &expected_terms.organization_id,
                        &expected_terms.agent_id,
                        &expected_terms.approval_id,
                    )
                    .await;
                return Err(ApprovalError::Expired);
            }
            return Err(ApprovalError::NotApproved);
        }
        ApprovalStatus::Approved => {}
    }

    let expected_digest = expected_terms.terms_digest();
    if record.terms != *expected_terms || !bool::from(record.terms_digest.ct_eq(&expected_digest)) {
        return Err(ApprovalError::TermsMismatch);
    }

    if now >= record.terms.expires_at {
        let _ = store
            .mark_expired(
                &expected_terms.organization_id,
                &expected_terms.agent_id,
                &expected_terms.approval_id,
            )
            .await;
        return Err(ApprovalError::Expired);
    }

    let owner_sig = record
        .owner_signature
        .ok_or(ApprovalError::InvalidSignature)?;
    verify_owner_signature(&record.owner_pubkey, expected_terms, &owner_sig)?;

    store
        .consume_approved(
            &expected_terms.organization_id,
            &expected_terms.agent_id,
            &expected_terms.approval_id,
            expected_digest,
            now,
        )
        .await
}

#[derive(Clone)]
pub struct MagicLinkSigner {
    base_url: String,
    signing_key: Vec<u8>,
}

impl fmt::Debug for MagicLinkSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MagicLinkSigner")
            .field("base_url", &self.base_url)
            .field("signing_key", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagicLinkClaims {
    pub approval_id: String,
    pub terms_digest: [u8; 32],
    pub nonce: String,
    pub expires_at: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireMagicLinkClaims {
    approval_id: String,
    terms_digest: String,
    nonce: String,
    expires_at: u64,
}

impl MagicLinkSigner {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "constructed by service config and tests")
    )]
    pub fn new(base_url: impl Into<String>, signing_key: Vec<u8>) -> Result<Self, ApprovalError> {
        let base_url = base_url.into();
        let trimmed = base_url.trim_end_matches('/').to_owned();
        if !(trimmed.starts_with("https://") || trimmed.starts_with("http://"))
            || trimmed.contains('?')
            || trimmed.contains('#')
            || signing_key.len() < MIN_SECRET_BYTES
        {
            return Err(ApprovalError::InvalidMagicLink);
        }
        Ok(Self {
            base_url: trimmed,
            signing_key,
        })
    }

    pub fn build_token(&self, claims: &MagicLinkClaims) -> Result<String, ApprovalError> {
        if !valid_id(&claims.approval_id) || !valid_nonce(&claims.nonce) || claims.expires_at == 0 {
            return Err(ApprovalError::InvalidMagicLink);
        }
        let wire = WireMagicLinkClaims {
            approval_id: claims.approval_id.clone(),
            terms_digest: encode_hex(&claims.terms_digest),
            nonce: claims.nonce.clone(),
            expires_at: claims.expires_at,
        };
        let payload = serde_json::to_vec(&wire).map_err(|_| ApprovalError::InvalidMagicLink)?;
        let payload_b64 = URL_SAFE_NO_PAD.encode(&payload);
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.signing_key)
            .map_err(|_| ApprovalError::InvalidMagicLink)?;
        mac.update(MAGIC_LINK_DOMAIN_SEPARATOR.as_bytes());
        mac.update(b"\n");
        mac.update(payload_b64.as_bytes());
        let tag_b64 = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        Ok(format!("{payload_b64}.{tag_b64}"))
    }

    pub fn build_url(&self, claims: &MagicLinkClaims) -> Result<String, ApprovalError> {
        let token = self.build_token(claims)?;
        Ok(format!(
            "{}/approvals/{}?token={token}",
            self.base_url, claims.approval_id
        ))
    }

    pub fn verify_token(
        &self,
        token: &str,
        expected_approval_id: &str,
        expected_terms_digest: &[u8; 32],
        now: u64,
    ) -> Result<MagicLinkClaims, ApprovalError> {
        let (payload_b64, tag_b64) = token
            .split_once('.')
            .ok_or(ApprovalError::InvalidMagicLink)?;
        if payload_b64.is_empty() || tag_b64.is_empty() || tag_b64.contains('.') {
            return Err(ApprovalError::InvalidMagicLink);
        }
        let tag = URL_SAFE_NO_PAD
            .decode(tag_b64)
            .map_err(|_| ApprovalError::InvalidMagicLink)?;
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.signing_key)
            .map_err(|_| ApprovalError::InvalidMagicLink)?;
        mac.update(MAGIC_LINK_DOMAIN_SEPARATOR.as_bytes());
        mac.update(b"\n");
        mac.update(payload_b64.as_bytes());
        mac.verify_slice(&tag)
            .map_err(|_| ApprovalError::InvalidMagicLink)?;

        let payload_bytes = URL_SAFE_NO_PAD
            .decode(payload_b64)
            .map_err(|_| ApprovalError::InvalidMagicLink)?;
        let wire: WireMagicLinkClaims =
            serde_json::from_slice(&payload_bytes).map_err(|_| ApprovalError::InvalidMagicLink)?;
        if !valid_id(&wire.approval_id) || !valid_nonce(&wire.nonce) {
            return Err(ApprovalError::InvalidMagicLink);
        }
        let terms_digest =
            decode_hex_32(&wire.terms_digest).ok_or(ApprovalError::InvalidMagicLink)?;
        if wire.approval_id != expected_approval_id {
            return Err(ApprovalError::InvalidMagicLink);
        }
        if !bool::from(terms_digest.ct_eq(expected_terms_digest)) {
            return Err(ApprovalError::TermsMismatch);
        }
        if now >= wire.expires_at {
            return Err(ApprovalError::Expired);
        }
        Ok(MagicLinkClaims {
            approval_id: wire.approval_id,
            terms_digest,
            nonce: wire.nonce,
            expires_at: wire.expires_at,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalWebhookPayload {
    pub version: u8,
    pub event: String,
    pub approval_id: String,
    pub organization_id: String,
    pub agent_id: String,
    pub network: String,
    pub mint: String,
    pub amount: String,
    pub destination: String,
    pub payer: String,
    pub transaction_sha256: String,
    pub terms_digest: String,
    pub expires_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub magic_link_url: Option<String>,
}

impl ApprovalWebhookPayload {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "constructed for webhook delivery and tests")
    )]
    pub fn from_record(record: &ApprovalRecord, magic_link_url: Option<String>) -> Self {
        Self {
            version: 1,
            event: WEBHOOK_EVENT_APPROVAL_REQUESTED.to_owned(),
            approval_id: record.terms.approval_id.clone(),
            organization_id: record.terms.organization_id.clone(),
            agent_id: record.terms.agent_id.clone(),
            network: record.terms.network.clone(),
            mint: record.terms.mint.clone(),
            amount: record.terms.amount.clone(),
            destination: record.terms.destination.clone(),
            payer: record.terms.payer.clone(),
            transaction_sha256: encode_hex(&record.terms.transaction_sha256),
            terms_digest: encode_hex(&record.terms_digest),
            expires_at: record.terms.expires_at,
            magic_link_url,
        }
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by webhook delivery and tests")
)]
pub fn sign_webhook_payload(
    secret: &[u8],
    webhook_id: &str,
    timestamp: u64,
    body: &[u8],
) -> Result<String, ApprovalError> {
    if secret.len() < MIN_SECRET_BYTES || webhook_id.is_empty() {
        return Err(ApprovalError::InvalidSignature);
    }
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret).map_err(|_| ApprovalError::InvalidSignature)?;
    mac.update(webhook_id.as_bytes());
    mac.update(b".");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    let sig = STANDARD.encode(mac.finalize().into_bytes());
    Ok(format!("v1,{sig}"))
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by webhook verification and tests")
)]
pub fn verify_webhook_signature(
    secret: &[u8],
    webhook_id: &str,
    timestamp: u64,
    body: &[u8],
    signature_header: &str,
) -> bool {
    if secret.len() < MIN_SECRET_BYTES || webhook_id.is_empty() {
        return false;
    }
    let Some(encoded) = signature_header.strip_prefix("v1,") else {
        return false;
    };
    let Ok(provided) = STANDARD.decode(encoded) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret) else {
        return false;
    };
    mac.update(webhook_id.as_bytes());
    mac.update(b".");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    mac.verify_slice(&provided).is_ok()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateApprovalRequest {
    approval_id: String,
    network: String,
    mint: String,
    amount: String,
    destination: String,
    payer: String,
    #[serde(default)]
    transaction: Option<String>,
    #[serde(default)]
    transaction_sha256: Option<String>,
    owner_pubkey: String,
    expires_at: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum OwnerDecision {
    Approve,
    Reject,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovalDecisionRequest {
    decision: OwnerDecision,
    #[serde(default)]
    owner_signature: Option<String>,
    #[serde(default)]
    magic_link_token: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ApprovalResponse {
    approval_id: String,
    organization_id: String,
    agent_id: String,
    network: String,
    mint: String,
    amount: String,
    destination: String,
    payer: String,
    transaction_sha256: String,
    terms_digest: String,
    owner_pubkey: String,
    status: ApprovalStatus,
    expires_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    decided_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    consumed_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    magic_link_url: Option<String>,
}

impl ApprovalResponse {
    fn from_record(record: &ApprovalRecord, magic_link_url: Option<String>) -> Self {
        Self {
            approval_id: record.terms.approval_id.clone(),
            organization_id: record.terms.organization_id.clone(),
            agent_id: record.terms.agent_id.clone(),
            network: record.terms.network.clone(),
            mint: record.terms.mint.clone(),
            amount: record.terms.amount.clone(),
            destination: record.terms.destination.clone(),
            payer: record.terms.payer.clone(),
            transaction_sha256: encode_hex(&record.terms.transaction_sha256),
            terms_digest: encode_hex(&record.terms_digest),
            owner_pubkey: bs58::encode(record.owner_pubkey).into_string(),
            status: record.status,
            expires_at: record.terms.expires_at,
            decided_at: record.decided_at,
            consumed_at: record.consumed_at,
            magic_link_url,
        }
    }
}

struct ApprovalState<A, Store> {
    auth: Arc<A>,
    store: Arc<Store>,
    magic_link: Option<Arc<MagicLinkSigner>>,
}

impl<A, Store> Clone for ApprovalState<A, Store> {
    fn clone(&self) -> Self {
        Self {
            auth: self.auth.clone(),
            store: self.store.clone(),
            magic_link: self.magic_link.clone(),
        }
    }
}

pub fn routes<A, Store, T>(
    auth: A,
    store: Store,
    magic_link: Option<MagicLinkSigner>,
) -> Router<T>
where
    A: RequestAuthenticator,
    Store: ApprovalStore,
{
    Router::new()
        .route(
            "/v1/organizations/{organization_id}/agents/{agent_id}/approvals",
            post(create_approval::<A, Store>),
        )
        .route(
            "/v1/organizations/{organization_id}/agents/{agent_id}/approvals/{approval_id}",
            get(get_approval::<A, Store>),
        )
        .route(
            "/v1/organizations/{organization_id}/agents/{agent_id}/approvals/{approval_id}/decision",
            post(decide_approval::<A, Store>),
        )
        .with_state(ApprovalState {
            auth: Arc::new(auth),
            store: Arc::new(store),
            magic_link: magic_link.map(Arc::new),
        })
}

async fn create_approval<A, Store>(
    State(state): State<ApprovalState<A, Store>>,
    OriginalUri(uri): OriginalUri,
    Path((organization_id, agent_id)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<ApprovalResponse>), StatusCode>
where
    A: RequestAuthenticator,
    Store: ApprovalStore,
{
    state
        .auth
        .authenticate(
            &organization_id,
            &agent_id,
            &method,
            &uri,
            &headers,
            &body,
        )
        .await?;

    let req: CreateApprovalRequest =
        serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let transaction_sha256 = match (req.transaction, req.transaction_sha256) {
        (Some(tx_b64), None) => {
            let wire = STANDARD.decode(&tx_b64).map_err(|_| StatusCode::BAD_REQUEST)?;
            if wire.is_empty() {
                return Err(StatusCode::BAD_REQUEST);
            }
            Sha256::digest(&wire).into()
        }
        (None, Some(hex)) => decode_hex_32(&hex).ok_or(StatusCode::BAD_REQUEST)?,
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    let owner_pubkey = decode_base58::<32>(&req.owner_pubkey).ok_or(StatusCode::BAD_REQUEST)?;
    let now = current_unix_secs().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    if req.expires_at <= now {
        return Err(StatusCode::BAD_REQUEST);
    }

    let terms = PaymentTerms {
        organization_id,
        agent_id,
        approval_id: req.approval_id,
        network: req.network,
        mint: req.mint,
        amount: req.amount,
        destination: req.destination,
        payer: req.payer,
        transaction_sha256,
        expires_at: req.expires_at,
    };
    let terms_digest = terms.terms_digest();
    let nonce = state
        .magic_link
        .as_ref()
        .map(|_| derive_magic_link_nonce(&terms_digest, now));
    let record = ApprovalRecord::new_pending(terms, owner_pubkey, nonce.clone())
        .map_err(ApprovalError::status_code)?;

    let magic_link_url = match (&state.magic_link, nonce) {
        (Some(signer), Some(nonce)) => Some(
            signer
                .build_url(&MagicLinkClaims {
                    approval_id: record.terms.approval_id.clone(),
                    terms_digest: record.terms_digest,
                    nonce,
                    expires_at: record.terms.expires_at,
                })
                .map_err(ApprovalError::status_code)?,
        ),
        _ => None,
    };

    state
        .store
        .create(&record)
        .await
        .map_err(ApprovalError::status_code)?;

    Ok((
        StatusCode::CREATED,
        Json(ApprovalResponse::from_record(&record, magic_link_url)),
    ))
}

async fn get_approval<A, Store>(
    State(state): State<ApprovalState<A, Store>>,
    OriginalUri(uri): OriginalUri,
    Path((organization_id, agent_id, approval_id)): Path<(String, String, String)>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ApprovalResponse>, StatusCode>
where
    A: RequestAuthenticator,
    Store: ApprovalStore,
{
    state
        .auth
        .authenticate(
            &organization_id,
            &agent_id,
            &method,
            &uri,
            &headers,
            &body,
        )
        .await?;
    if !valid_id(&approval_id) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let record = state
        .store
        .get(&organization_id, &agent_id, &approval_id)
        .await
        .map_err(ApprovalError::status_code)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(ApprovalResponse::from_record(&record, None)))
}

async fn decide_approval<A, Store>(
    State(state): State<ApprovalState<A, Store>>,
    OriginalUri(uri): OriginalUri,
    Path((organization_id, agent_id, approval_id)): Path<(String, String, String)>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ApprovalResponse>, StatusCode>
where
    A: RequestAuthenticator,
    Store: ApprovalStore,
{
    if !valid_id(&organization_id) || !valid_id(&agent_id) || !valid_id(&approval_id) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let req: ApprovalDecisionRequest =
        serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let now = current_unix_secs().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;

    let record = state
        .store
        .get(&organization_id, &agent_id, &approval_id)
        .await
        .map_err(ApprovalError::status_code)?
        .ok_or(StatusCode::NOT_FOUND)?;

    let mut used_magic_link = false;
    if let Some(token) = req.magic_link_token.as_deref() {
        let signer = state
            .magic_link
            .as_ref()
            .ok_or(StatusCode::UNAUTHORIZED)?;
        if record.magic_link_consumed {
            return Err(ApprovalError::AlreadyUsed.status_code());
        }
        let claims = signer
            .verify_token(token, &approval_id, &record.terms_digest, now)
            .map_err(ApprovalError::status_code)?;
        if record.magic_link_nonce.as_deref() != Some(claims.nonce.as_str()) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        used_magic_link = true;
    }

    if record.status != ApprovalStatus::Pending {
        return Err(decision_conflict_error(&record, now).status_code());
    }
    if now >= record.terms.expires_at {
        let _ = state
            .store
            .mark_expired(&organization_id, &agent_id, &approval_id)
            .await;
        return Err(ApprovalError::Expired.status_code());
    }

    let (next_status, owner_sig) = match req.decision {
        OwnerDecision::Approve => {
            let sig_b58 = req
                .owner_signature
                .as_deref()
                .ok_or(StatusCode::UNAUTHORIZED)?;
            let sig_bytes = decode_base58::<64>(sig_b58).ok_or(StatusCode::UNAUTHORIZED)?;
            verify_owner_signature(&record.owner_pubkey, &record.terms, &sig_bytes)
                .map_err(ApprovalError::status_code)?;
            (ApprovalStatus::Approved, Some(sig_bytes))
        }
        OwnerDecision::Reject => {
            if !used_magic_link {
                state
                    .auth
                    .authenticate(
                        &organization_id,
                        &agent_id,
                        &method,
                        &uri,
                        &headers,
                        &body,
                    )
                    .await?;
            }
            (ApprovalStatus::Rejected, None)
        }
    };

    let updated = state
        .store
        .record_decision(
            &organization_id,
            &agent_id,
            &approval_id,
            next_status,
            owner_sig,
            now,
            used_magic_link,
        )
        .await
        .map_err(ApprovalError::status_code)?;

    Ok(Json(ApprovalResponse::from_record(&updated, None)))
}

fn current_unix_secs() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

fn valid_nonce(nonce: &str) -> bool {
    (16..=64).contains(&nonce.len())
        && nonce
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn derive_magic_link_nonce(terms_digest: &[u8; 32], now: u64) -> String {
    let mut hash = Sha256::new();
    hash.update(b"tsix-magic-link-nonce-v1");
    hash.update(terms_digest);
    hash.update(now.to_be_bytes());
    let digest = hash.finalize();
    encode_hex(&digest[..16])
}

pub fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn decode_hex_32(input: &str) -> Option<[u8; 32]> {
    if input.len() != 64 {
        return None;
    }
    let bytes = input.as_bytes();
    let mut out = [0u8; 32];
    for (index, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[index * 2])?;
        let lo = hex_nibble(bytes[index * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read as _, Write as _},
        net::{SocketAddr, TcpStream},
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    use axum::http::Uri;
    use ed25519_dalek::{Signer as _, SigningKey};
    use serde_json::{json, Value};
    use tokio::net::TcpListener;

    use super::*;
    use crate::{
        execution::{
            execute_evaluated, payload_hash, ExecutionOutcome, ExecutionRequest,
            InMemoryExecutionStore, SignedTransaction, Signer as ExecSigner, SignerError,
            SubmissionOutcome, SubmitError, TransactionSubmitter,
        },
        inspection::{
            associated_token_account,
            tests::{legacy_transaction, sign, swig_wallet, transfer_checked},
            Address, TOKEN_PROGRAM,
        },
        inspections::{EvaluatedInspection, InspectionVerdict},
    };

    const PAYER: Address = Address([0x11; 32]);
    const DESTINATION: Address = Address([0x13; 32]);
    const OTHER_DESTINATION: Address = Address([0x23; 32]);
    const MINT: Address = Address([0x14; 32]);
    const OTHER_MINT: Address = Address([0x24; 32]);
    const OTHER_PAYER: Address = Address([0x21; 32]);
    const SWIG_ACCOUNT: Address = Address([0x15; 32]);
    const NOW: u64 = 1_800_000_000;
    const EXPIRES_AT: u64 = NOW + 600;

    fn b58(address: Address) -> String {
        bs58::encode(address.0).into_string()
    }

    fn sample_wire(amount: u64) -> Vec<u8> {
        let wallet = swig_wallet(SWIG_ACCOUNT);
        let source = associated_token_account(wallet, TOKEN_PROGRAM, MINT).unwrap();
        let inner = transfer_checked(TOKEN_PROGRAM, source, MINT, DESTINATION, wallet, amount);
        let ix = sign(SWIG_ACCOUNT, wallet, PAYER, 1, &[inner]);
        legacy_transaction(PAYER, &[ix])
    }

    fn sample_intent(amount: u64) -> PaymentIntent {
        let wallet = swig_wallet(SWIG_ACCOUNT);
        let source = associated_token_account(wallet, TOKEN_PROGRAM, MINT).unwrap();
        PaymentIntent {
            payer: PAYER,
            source_token_account: source,
            destination_token_account: DESTINATION,
            mint: MINT,
            amount,
            decimals: 6,
        }
    }

    fn sample_terms(amount: u64) -> PaymentTerms {
        let wire = sample_wire(amount);
        let intent = sample_intent(amount);
        PaymentTerms::from_wire_and_intent(
            "acme",
            "treasury",
            "appr_01",
            "solana-devnet",
            &wire,
            &intent,
            EXPIRES_AT,
        )
        .unwrap()
    }

    fn owner_key() -> SigningKey {
        SigningKey::from_bytes(&[42; 32])
    }

    fn sign_terms(key: &SigningKey, terms: &PaymentTerms) -> [u8; 64] {
        key.sign(&terms.canonical_message()).to_bytes()
    }

    struct CountingSigner {
        calls: AtomicUsize,
    }

    impl CountingSigner {
        fn new() -> Self {
            Self {
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl ExecSigner for CountingSigner {
        async fn sign(&self, transaction: &[u8]) -> Result<SignedTransaction, SignerError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let mut signed = transaction.to_vec();
            if signed.len() >= 65 {
                signed[1..65].fill(0x5a);
            }
            Ok(SignedTransaction {
                transaction: signed,
                activity_id: "act_approval_01".into(),
            })
        }
    }

    struct CountingSubmitter {
        calls: AtomicUsize,
    }

    impl CountingSubmitter {
        fn new() -> Self {
            Self {
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl TransactionSubmitter for CountingSubmitter {
        async fn submit(&self, _signed_tx: &[u8]) -> Result<SubmissionOutcome, SubmitError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(SubmissionOutcome::Confirmed {
                signature: bs58::encode([0x5a; 64]).into_string(),
            })
        }
    }

    struct AllowAllAuth;

    impl RequestAuthenticator for AllowAllAuth {
        async fn authenticate(
            &self,
            _organization_id: &str,
            _agent_id: &str,
            _method: &Method,
            _uri: &Uri,
            _headers: &HeaderMap,
            _body: &[u8],
        ) -> Result<(), StatusCode> {
            Ok(())
        }
    }

    async fn serve_approvals(
        store: Arc<InMemoryApprovalStore>,
        magic_link: Option<MagicLinkSigner>,
    ) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router: Router<()> = routes(AllowAllAuth, store, magic_link);
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (addr, server)
    }

    async fn http_request(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: &str,
    ) -> (u16, String) {
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let raw = tokio::task::spawn_blocking(move || {
            let mut stream = TcpStream::connect(addr).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        })
        .await
        .unwrap();
        let (headers, resp_body) = raw.split_once("\r\n\r\n").unwrap();
        let status = headers
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        (status, resp_body.to_owned())
    }

    #[tokio::test]
    async fn valid_owner_approval_consumes_and_allows_execution() {
        let store = InMemoryApprovalStore::default();
        let owner = owner_key();
        let wire = sample_wire(500_000);
        let intent = sample_intent(500_000);
        let terms = PaymentTerms::from_wire_and_intent(
            "acme",
            "treasury",
            "appr_exec_01",
            "solana-devnet",
            &wire,
            &intent,
            EXPIRES_AT,
        )
        .unwrap();

        let pending =
            ApprovalRecord::new_pending(terms.clone(), owner.verifying_key().to_bytes(), None)
                .unwrap();
        store.create(&pending).await.unwrap();

        let owner_sig = sign_terms(&owner, &terms);
        verify_owner_signature(&pending.owner_pubkey, &terms, &owner_sig).unwrap();
        store
            .record_decision(
                "acme",
                "treasury",
                "appr_exec_01",
                ApprovalStatus::Approved,
                Some(owner_sig),
                NOW,
                false,
            )
            .await
            .unwrap();

        let consumed = verify_approval_for_execution(&store, &terms, NOW + 10)
            .await
            .unwrap();
        assert_eq!(consumed.status, ApprovalStatus::Consumed);
        assert_eq!(consumed.consumed_at, Some(NOW + 10));

        let exec_store = InMemoryExecutionStore::default();
        let signer = CountingSigner::new();
        let submitter = CountingSubmitter::new();
        let evaluation = EvaluatedInspection {
            inspection_id: "insp_approval_01".into(),
            verdict: InspectionVerdict::Allow,
            reasons: Vec::new(),
            as_of_slot: 412_000_017,
        };
        let receipt = execute_evaluated(
            &exec_store,
            &signer,
            &submitter,
            &ExecutionRequest {
                organization_id: "acme",
                agent_id: "treasury",
                idempotency_key: "idem-approval-01",
                wire: &wire,
                payload_hash: payload_hash(&wire, &intent),
            },
            &evaluation,
        )
        .await
        .unwrap();
        assert_eq!(receipt.outcome, ExecutionOutcome::Confirmed);
        assert_eq!(signer.calls.load(Ordering::SeqCst), 1);
        assert_eq!(submitter.calls.load(Ordering::SeqCst), 1);

        let replay = verify_approval_for_execution(&store, &terms, NOW + 11)
            .await
            .unwrap_err();
        assert_eq!(replay, ApprovalError::AlreadyUsed);
    }

    #[tokio::test]
    async fn changing_any_payment_term_invalidates_approval_and_refuses_execution() {
        let store = InMemoryApprovalStore::default();
        let owner = owner_key();
        let terms = sample_terms(1_000_000);
        let pending =
            ApprovalRecord::new_pending(terms.clone(), owner.verifying_key().to_bytes(), None)
                .unwrap();
        store.create(&pending).await.unwrap();
        let sig = sign_terms(&owner, &terms);
        store
            .record_decision(
                &terms.organization_id,
                &terms.agent_id,
                &terms.approval_id,
                ApprovalStatus::Approved,
                Some(sig),
                NOW,
                false,
            )
            .await
            .unwrap();

        let mut changed_amount = terms.clone();
        changed_amount.amount = "1000001".into();

        let mut changed_destination = terms.clone();
        changed_destination.destination = b58(OTHER_DESTINATION);

        let mut changed_mint = terms.clone();
        changed_mint.mint = b58(OTHER_MINT);

        let mut changed_payer = terms.clone();
        changed_payer.payer = b58(OTHER_PAYER);

        let mut changed_network = terms.clone();
        changed_network.network = "solana-localnet".into();

        let mut changed_tx = terms.clone();
        changed_tx.transaction_sha256[0] ^= 0x01;

        let mut changed_expiry = terms.clone();
        changed_expiry.expires_at += 1;

        let signer = CountingSigner::new();
        for (label, mutated) in [
            ("amount +1 base unit", changed_amount),
            ("destination", changed_destination),
            ("mint", changed_mint),
            ("payer", changed_payer),
            ("network", changed_network),
            ("transaction bytes", changed_tx),
            ("expires_at", changed_expiry),
        ] {
            assert_ne!(
                mutated.terms_digest(),
                terms.terms_digest(),
                "{label} must change terms_digest"
            );
            assert_eq!(
                verify_owner_signature(&pending.owner_pubkey, &mutated, &sig),
                Err(ApprovalError::InvalidSignature),
                "{label} must fail Ed25519 signature verification"
            );
            let err = verify_approval_for_execution(&store, &mutated, NOW + 5)
                .await
                .unwrap_err();
            assert_eq!(
                err,
                ApprovalError::TermsMismatch,
                "{label} must fail with TermsMismatch"
            );
        }
        assert_eq!(signer.calls.load(Ordering::SeqCst), 0);

        let still_valid = verify_approval_for_execution(&store, &terms, NOW + 5)
            .await
            .unwrap();
        assert_eq!(still_valid.status, ApprovalStatus::Consumed);
    }

    #[tokio::test]
    async fn expired_rejected_pending_and_invalid_signature_approvals_are_refused() {
        let store = InMemoryApprovalStore::default();
        let owner = owner_key();
        let wrong_owner = SigningKey::from_bytes(&[99; 32]);

        let mut terms_expired = sample_terms(100);
        terms_expired.approval_id = "appr_expired".into();
        let rec_expired = ApprovalRecord::new_pending(
            terms_expired.clone(),
            owner.verifying_key().to_bytes(),
            None,
        )
        .unwrap();
        store.create(&rec_expired).await.unwrap();
        let sig_expired = sign_terms(&owner, &terms_expired);
        store
            .record_decision(
                "acme",
                "treasury",
                "appr_expired",
                ApprovalStatus::Approved,
                Some(sig_expired),
                NOW,
                false,
            )
            .await
            .unwrap();
        assert_eq!(
            verify_approval_for_execution(&store, &terms_expired, EXPIRES_AT).await,
            Err(ApprovalError::Expired)
        );
        assert_eq!(
            store.get("acme", "treasury", "appr_expired").await.unwrap().unwrap().status,
            ApprovalStatus::Expired
        );

        let mut terms_rejected = sample_terms(200);
        terms_rejected.approval_id = "appr_rejected".into();
        let rec_rejected = ApprovalRecord::new_pending(
            terms_rejected.clone(),
            owner.verifying_key().to_bytes(),
            None,
        )
        .unwrap();
        store.create(&rec_rejected).await.unwrap();
        store
            .record_decision(
                "acme",
                "treasury",
                "appr_rejected",
                ApprovalStatus::Rejected,
                None,
                NOW,
                false,
            )
            .await
            .unwrap();
        assert_eq!(
            verify_approval_for_execution(&store, &terms_rejected, NOW + 1).await,
            Err(ApprovalError::Rejected)
        );

        let mut terms_pending = sample_terms(300);
        terms_pending.approval_id = "appr_pending".into();
        let rec_pending = ApprovalRecord::new_pending(
            terms_pending.clone(),
            owner.verifying_key().to_bytes(),
            None,
        )
        .unwrap();
        store.create(&rec_pending).await.unwrap();
        assert_eq!(
            verify_approval_for_execution(&store, &terms_pending, NOW + 1).await,
            Err(ApprovalError::NotApproved)
        );

        let mut terms_bad_sig = sample_terms(400);
        terms_bad_sig.approval_id = "appr_bad_sig".into();
        let rec_bad_sig = ApprovalRecord::new_pending(
            terms_bad_sig.clone(),
            owner.verifying_key().to_bytes(),
            None,
        )
        .unwrap();
        store.create(&rec_bad_sig).await.unwrap();
        let bad_sig = sign_terms(&wrong_owner, &terms_bad_sig);
        store
            .record_decision(
                "acme",
                "treasury",
                "appr_bad_sig",
                ApprovalStatus::Approved,
                Some(bad_sig),
                NOW,
                false,
            )
            .await
            .unwrap();
        assert_eq!(
            verify_approval_for_execution(&store, &terms_bad_sig, NOW + 1).await,
            Err(ApprovalError::InvalidSignature)
        );
    }

    #[test]
    fn webhook_and_magic_link_reject_tampered_tokens_and_never_leak_secrets() {
        let secret = vec![0x77u8; 32];
        let signer = MagicLinkSigner::new("https://approvals.tsix.example/", secret.clone()).unwrap();
        let debug_repr = format!("{signer:?}");
        assert!(debug_repr.contains("[REDACTED]"));
        assert!(!debug_repr.contains("77"));

        let terms = sample_terms(750_000);
        let digest = terms.terms_digest();
        let claims = MagicLinkClaims {
            approval_id: terms.approval_id.clone(),
            terms_digest: digest,
            nonce: "nonce_0123456789abcdef".into(),
            expires_at: EXPIRES_AT,
        };
        let url = signer.build_url(&claims).unwrap();
        assert!(url.starts_with("https://approvals.tsix.example/approvals/appr_01?token="));
        let token = url.split("?token=").nth(1).unwrap();

        let verified = signer
            .verify_token(token, &terms.approval_id, &digest, NOW + 10)
            .unwrap();
        assert_eq!(verified, claims);

        assert_eq!(
            signer.verify_token(token, &terms.approval_id, &digest, EXPIRES_AT),
            Err(ApprovalError::Expired)
        );
        assert_eq!(
            signer.verify_token(token, "appr_other", &digest, NOW + 10),
            Err(ApprovalError::InvalidMagicLink)
        );
        let mut wrong_digest = digest;
        wrong_digest[0] ^= 0xff;
        assert_eq!(
            signer.verify_token(token, &terms.approval_id, &wrong_digest, NOW + 10),
            Err(ApprovalError::TermsMismatch)
        );

        let mut tampered_bytes = token.as_bytes().to_vec();
        let last = tampered_bytes.len() - 1;
        tampered_bytes[last] = if tampered_bytes[last] == b'A' { b'B' } else { b'A' };
        let tampered_token = String::from_utf8(tampered_bytes).unwrap();
        assert_eq!(
            signer.verify_token(&tampered_token, &terms.approval_id, &digest, NOW + 10),
            Err(ApprovalError::InvalidMagicLink)
        );

        let wrong_signer =
            MagicLinkSigner::new("https://approvals.tsix.example", vec![0x88u8; 32]).unwrap();
        assert_eq!(
            wrong_signer.verify_token(token, &terms.approval_id, &digest, NOW + 10),
            Err(ApprovalError::InvalidMagicLink)
        );

        let owner = owner_key();
        let record =
            ApprovalRecord::new_pending(terms, owner.verifying_key().to_bytes(), Some(claims.nonce))
                .unwrap();
        let payload = ApprovalWebhookPayload::from_record(&record, Some(url));
        let body = serde_json::to_vec(&payload).unwrap();
        let sig_header = sign_webhook_payload(&secret, "wh_01", NOW, &body).unwrap();
        assert!(verify_webhook_signature(&secret, "wh_01", NOW, &body, &sig_header));
        assert!(!verify_webhook_signature(&secret, "wh_02", NOW, &body, &sig_header));
        assert!(!verify_webhook_signature(&secret, "wh_01", NOW + 1, &body, &sig_header));
        let mut tampered_body = body.clone();
        tampered_body[0] ^= 0x01;
        assert!(!verify_webhook_signature(&secret, "wh_01", NOW, &tampered_body, &sig_header));
    }

    #[tokio::test]
    async fn axum_handlers_create_approve_and_reject_tampered_magic_link_and_replay() {
        let store = Arc::new(InMemoryApprovalStore::default());
        let ml_signer =
            MagicLinkSigner::new("https://app.tsix.example", vec![0x33u8; 32]).unwrap();
        let (addr, server) = serve_approvals(store.clone(), Some(ml_signer)).await;

        let owner = owner_key();
        let wire = sample_wire(250_000);
        let now = current_unix_secs().unwrap();
        let expires_at = now + 600;
        let create_body = json!({
            "approval_id": "appr_http_01",
            "network": "solana-devnet",
            "mint": b58(MINT),
            "amount": "250000",
            "destination": b58(DESTINATION),
            "payer": b58(PAYER),
            "transaction": STANDARD.encode(&wire),
            "owner_pubkey": bs58::encode(owner.verifying_key().to_bytes()).into_string(),
            "expires_at": expires_at,
        })
        .to_string();

        let (status, resp) = http_request(
            addr,
            "POST",
            "/v1/organizations/acme/agents/treasury/approvals",
            &create_body,
        )
        .await;
        assert_eq!(status, 201, "create response: {resp}");
        let created: Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(created["status"], "pending");
        let magic_url = created["magic_link_url"].as_str().unwrap();
        let token = magic_url.split("?token=").nth(1).unwrap().to_owned();

        let (get_status, get_resp) = http_request(
            addr,
            "GET",
            "/v1/organizations/acme/agents/treasury/approvals/appr_http_01",
            "",
        )
        .await;
        assert_eq!(get_status, 200);
        let fetched: Value = serde_json::from_str(&get_resp).unwrap();
        assert_eq!(fetched["terms_digest"], created["terms_digest"]);

        let terms = PaymentTerms::from_wire_and_intent(
            "acme",
            "treasury",
            "appr_http_01",
            "solana-devnet",
            &wire,
            &sample_intent(250_000),
            expires_at,
        )
        .unwrap();
        let owner_sig_b58 = bs58::encode(sign_terms(&owner, &terms)).into_string();

        let tampered_token_body = json!({
            "decision": "approve",
            "owner_signature": owner_sig_b58,
            "magic_link_token": format!("{token}x"),
        })
        .to_string();
        let (bad_ml_status, _) = http_request(
            addr,
            "POST",
            "/v1/organizations/acme/agents/treasury/approvals/appr_http_01/decision",
            &tampered_token_body,
        )
        .await;
        assert_eq!(bad_ml_status, 401);

        let wrong_owner = SigningKey::from_bytes(&[9; 32]);
        let wrong_sig_body = json!({
            "decision": "approve",
            "owner_signature": bs58::encode(sign_terms(&wrong_owner, &terms)).into_string(),
            "magic_link_token": token,
        })
        .to_string();
        let (bad_sig_status, _) = http_request(
            addr,
            "POST",
            "/v1/organizations/acme/agents/treasury/approvals/appr_http_01/decision",
            &wrong_sig_body,
        )
        .await;
        assert_eq!(bad_sig_status, 401);

        let approve_body = json!({
            "decision": "approve",
            "owner_signature": owner_sig_b58,
            "magic_link_token": token,
        })
        .to_string();
        let (ok_status, ok_resp) = http_request(
            addr,
            "POST",
            "/v1/organizations/acme/agents/treasury/approvals/appr_http_01/decision",
            &approve_body,
        )
        .await;
        assert_eq!(ok_status, 200, "approve response: {ok_resp}");
        let approved: Value = serde_json::from_str(&ok_resp).unwrap();
        assert_eq!(approved["status"], "approved");

        let (replay_status, _) = http_request(
            addr,
            "POST",
            "/v1/organizations/acme/agents/treasury/approvals/appr_http_01/decision",
            &approve_body,
        )
        .await;
        assert_eq!(replay_status, 409);

        let consumed = verify_approval_for_execution(&store, &terms, now + 1)
            .await
            .unwrap();
        assert_eq!(consumed.status, ApprovalStatus::Consumed);

        server.abort();
    }
}
