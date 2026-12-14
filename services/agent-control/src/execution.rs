use std::{
    collections::HashMap,
    fmt::{self, Write},
    future::Future,
    sync::Arc,
};

use axum::{
    body::Bytes,
    extract::{OriginalUri, Path, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    routing::post,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx_core::{query::query, query_as::query_as};
use sqlx_postgres::PgPool;
use tokio::sync::Mutex;

use crate::{
    inspection::PaymentIntent,
    inspections::{self, EvaluatedInspection, InspectionVerdict, PolicyLookup},
    request_auth,
    simulation::Simulator,
};

const MAX_IDEMPOTENCY_KEY_LEN: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "constructed by TurnkeySigner integration (PR #134)"
    )
)]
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
            Self::UnexpectedIdentity => "signer credential is not a verified non-root user",
            Self::InvalidTransaction => "invalid Solana transaction or signing account",
            Self::Rejected => "signer rejected the signing request",
            Self::RequiresApproval => "signer requires approval for the signing request",
            Self::Unresolved => "signing outcome is unresolved",
            Self::InvalidResponse => "signer returned an invalid signed transaction",
        })
    }
}

impl std::error::Error for SignerError {}

#[derive(Debug, Clone, PartialEq, Eq)]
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

impl<S: Signer> Signer for Option<S> {
    async fn sign(&self, transaction: &[u8]) -> Result<SignedTransaction, SignerError> {
        match self {
            Some(signer) => signer.sign(transaction).await,
            None => Err(SignerError::InvalidConfiguration),
        }
    }
}

impl<S: Signer> Signer for Arc<S> {
    async fn sign(&self, transaction: &[u8]) -> Result<SignedTransaction, SignerError> {
        (**self).sign(transaction).await
    }
}

pub struct UnconfiguredSigner;

impl Signer for UnconfiguredSigner {
    async fn sign(&self, _transaction: &[u8]) -> Result<SignedTransaction, SignerError> {
        Err(SignerError::InvalidConfiguration)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "constructed by RPC submitter integrations")
)]
pub enum SubmissionOutcome {
    Submitted { signature: String },
    Confirmed { signature: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "constructed by RPC submitter integrations")
)]
pub enum SubmitError {
    InvalidConfiguration,
    Rejected,
    TimedOut,
    Ambiguous,
}

impl fmt::Display for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidConfiguration => "invalid submitter configuration",
            Self::Rejected => "transaction submission was rejected",
            Self::TimedOut => "transaction submission timed out",
            Self::Ambiguous => "transaction submission outcome is ambiguous",
        })
    }
}

impl std::error::Error for SubmitError {}

pub trait TransactionSubmitter: Send + Sync {
    fn submit(
        &self,
        signed_tx: &[u8],
    ) -> impl Future<Output = Result<SubmissionOutcome, SubmitError>> + Send;
}

impl<T: TransactionSubmitter> TransactionSubmitter for Option<T> {
    async fn submit(&self, signed_tx: &[u8]) -> Result<SubmissionOutcome, SubmitError> {
        match self {
            Some(submitter) => submitter.submit(signed_tx).await,
            None => Err(SubmitError::InvalidConfiguration),
        }
    }
}

impl<T: TransactionSubmitter> TransactionSubmitter for Arc<T> {
    async fn submit(&self, signed_tx: &[u8]) -> Result<SubmissionOutcome, SubmitError> {
        (**self).submit(signed_tx).await
    }
}

pub struct UnconfiguredSubmitter;

impl TransactionSubmitter for UnconfiguredSubmitter {
    async fn submit(&self, _signed_tx: &[u8]) -> Result<SubmissionOutcome, SubmitError> {
        Err(SubmitError::InvalidConfiguration)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionOutcome {
    Submitted,
    Confirmed,
    Denied,
    RequiresApproval,
    Unresolved,
}

impl ExecutionOutcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Submitted => "submitted",
            Self::Confirmed => "confirmed",
            Self::Denied => "denied",
            Self::RequiresApproval => "requires_approval",
            Self::Unresolved => "unresolved",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "submitted" => Some(Self::Submitted),
            "confirmed" => Some(Self::Confirmed),
            "denied" => Some(Self::Denied),
            "requires_approval" => Some(Self::RequiresApproval),
            "unresolved" => Some(Self::Unresolved),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionReceipt {
    pub execution_id: String,
    pub idempotency_key: String,
    pub outcome: ExecutionOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signer_activity_id: Option<String>,
    pub inspection_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupOutcome {
    Existing(ExecutionReceipt),
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReserveOutcome {
    Reserved,
    Existing(ExecutionReceipt),
    Conflict,
}

pub trait ExecutionStore: Send + Sync + 'static {
    fn lookup(
        &self,
        organization_id: &str,
        agent_id: &str,
        idempotency_key: &str,
        payload_hash: [u8; 32],
    ) -> impl Future<Output = Result<Option<LookupOutcome>, StoreError>> + Send;

    fn reserve(
        &self,
        organization_id: &str,
        agent_id: &str,
        payload_hash: [u8; 32],
        initial_receipt: &ExecutionReceipt,
    ) -> impl Future<Output = Result<ReserveOutcome, StoreError>> + Send;

    fn update(
        &self,
        organization_id: &str,
        agent_id: &str,
        receipt: &ExecutionReceipt,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn release(
        &self,
        organization_id: &str,
        agent_id: &str,
        idempotency_key: &str,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
}

impl<S: ExecutionStore> ExecutionStore for Arc<S> {
    async fn lookup(
        &self,
        organization_id: &str,
        agent_id: &str,
        idempotency_key: &str,
        payload_hash: [u8; 32],
    ) -> Result<Option<LookupOutcome>, StoreError> {
        (**self)
            .lookup(organization_id, agent_id, idempotency_key, payload_hash)
            .await
    }

    async fn reserve(
        &self,
        organization_id: &str,
        agent_id: &str,
        payload_hash: [u8; 32],
        initial_receipt: &ExecutionReceipt,
    ) -> Result<ReserveOutcome, StoreError> {
        (**self)
            .reserve(organization_id, agent_id, payload_hash, initial_receipt)
            .await
    }

    async fn update(
        &self,
        organization_id: &str,
        agent_id: &str,
        receipt: &ExecutionReceipt,
    ) -> Result<(), StoreError> {
        (**self).update(organization_id, agent_id, receipt).await
    }

    async fn release(
        &self,
        organization_id: &str,
        agent_id: &str,
        idempotency_key: &str,
    ) -> Result<(), StoreError> {
        (**self)
            .release(organization_id, agent_id, idempotency_key)
            .await
    }
}

pub struct PgExecutionStore {
    db: PgPool,
}

impl PgExecutionStore {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}

type StoredReceiptRow = (
    Vec<u8>,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
);

fn receipt_from_row(
    idempotency_key: &str,
    row: StoredReceiptRow,
) -> Result<([u8; 32], ExecutionReceipt), StoreError> {
    let (payload_hash, execution_id, outcome, signature, signer_activity_id, inspection_id) = row;
    let payload_hash: [u8; 32] = payload_hash.try_into().map_err(|_| StoreError)?;
    let outcome = ExecutionOutcome::parse(&outcome).ok_or(StoreError)?;
    Ok((
        payload_hash,
        ExecutionReceipt {
            execution_id,
            idempotency_key: idempotency_key.to_owned(),
            outcome,
            signature,
            signer_activity_id,
            inspection_id,
        },
    ))
}

impl ExecutionStore for PgExecutionStore {
    async fn lookup(
        &self,
        organization_id: &str,
        agent_id: &str,
        idempotency_key: &str,
        payload_hash: [u8; 32],
    ) -> Result<Option<LookupOutcome>, StoreError> {
        let row: Option<StoredReceiptRow> = query_as(
            "SELECT payload_hash, execution_id, outcome, signature, signer_activity_id, inspection_id
             FROM agent_control.execution_receipts
             WHERE organization_id = $1 AND agent_id = $2 AND idempotency_key = $3",
        )
        .bind(organization_id)
        .bind(agent_id)
        .bind(idempotency_key)
        .fetch_optional(&self.db)
        .await
        .map_err(|_| StoreError)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let (stored_hash, receipt) = receipt_from_row(idempotency_key, row)?;
        if stored_hash == payload_hash {
            Ok(Some(LookupOutcome::Existing(receipt)))
        } else {
            Ok(Some(LookupOutcome::Conflict))
        }
    }

    async fn reserve(
        &self,
        organization_id: &str,
        agent_id: &str,
        payload_hash: [u8; 32],
        initial_receipt: &ExecutionReceipt,
    ) -> Result<ReserveOutcome, StoreError> {
        let inserted = query(
            "INSERT INTO agent_control.execution_receipts
              (organization_id, agent_id, idempotency_key, payload_hash, execution_id, outcome,
               signature, signer_activity_id, inspection_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (organization_id, agent_id, idempotency_key) DO NOTHING",
        )
        .bind(organization_id)
        .bind(agent_id)
        .bind(&initial_receipt.idempotency_key)
        .bind(payload_hash.as_slice())
        .bind(&initial_receipt.execution_id)
        .bind(initial_receipt.outcome.as_str())
        .bind(&initial_receipt.signature)
        .bind(&initial_receipt.signer_activity_id)
        .bind(&initial_receipt.inspection_id)
        .execute(&self.db)
        .await
        .map_err(|_| StoreError)?;
        if inserted.rows_affected() == 1 {
            return Ok(ReserveOutcome::Reserved);
        }
        match self
            .lookup(
                organization_id,
                agent_id,
                &initial_receipt.idempotency_key,
                payload_hash,
            )
            .await?
        {
            Some(LookupOutcome::Existing(receipt)) => Ok(ReserveOutcome::Existing(receipt)),
            Some(LookupOutcome::Conflict) => Ok(ReserveOutcome::Conflict),
            None => Err(StoreError),
        }
    }

    async fn update(
        &self,
        organization_id: &str,
        agent_id: &str,
        receipt: &ExecutionReceipt,
    ) -> Result<(), StoreError> {
        let updated = query(
            "UPDATE agent_control.execution_receipts
             SET outcome = $4, signature = $5, signer_activity_id = $6, updated_at = now()
             WHERE organization_id = $1 AND agent_id = $2 AND idempotency_key = $3",
        )
        .bind(organization_id)
        .bind(agent_id)
        .bind(&receipt.idempotency_key)
        .bind(receipt.outcome.as_str())
        .bind(&receipt.signature)
        .bind(&receipt.signer_activity_id)
        .execute(&self.db)
        .await
        .map_err(|_| StoreError)?;
        if updated.rows_affected() == 1 {
            Ok(())
        } else {
            Err(StoreError)
        }
    }

    async fn release(
        &self,
        organization_id: &str,
        agent_id: &str,
        idempotency_key: &str,
    ) -> Result<(), StoreError> {
        query(
            "DELETE FROM agent_control.execution_receipts
             WHERE organization_id = $1 AND agent_id = $2 AND idempotency_key = $3",
        )
        .bind(organization_id)
        .bind(agent_id)
        .bind(idempotency_key)
        .execute(&self.db)
        .await
        .map_err(|_| StoreError)?;
        Ok(())
    }
}

type IdempotencySlot = (String, String, String);
type StoredReceipt = ([u8; 32], ExecutionReceipt);

#[derive(Default)]
#[cfg_attr(not(test), expect(dead_code, reason = "in-memory store for tests and local harnesses"))]
pub struct InMemoryExecutionStore {
    entries: Mutex<HashMap<IdempotencySlot, StoredReceipt>>,
}

impl ExecutionStore for InMemoryExecutionStore {
    async fn lookup(
        &self,
        organization_id: &str,
        agent_id: &str,
        idempotency_key: &str,
        payload_hash: [u8; 32],
    ) -> Result<Option<LookupOutcome>, StoreError> {
        let guard = self.entries.lock().await;
        let key = (
            organization_id.to_owned(),
            agent_id.to_owned(),
            idempotency_key.to_owned(),
        );
        let Some((stored_hash, receipt)) = guard.get(&key) else {
            return Ok(None);
        };
        if *stored_hash == payload_hash {
            Ok(Some(LookupOutcome::Existing(receipt.clone())))
        } else {
            Ok(Some(LookupOutcome::Conflict))
        }
    }

    async fn reserve(
        &self,
        organization_id: &str,
        agent_id: &str,
        payload_hash: [u8; 32],
        initial_receipt: &ExecutionReceipt,
    ) -> Result<ReserveOutcome, StoreError> {
        let mut guard = self.entries.lock().await;
        let key = (
            organization_id.to_owned(),
            agent_id.to_owned(),
            initial_receipt.idempotency_key.clone(),
        );
        if let Some((stored_hash, receipt)) = guard.get(&key) {
            return if *stored_hash == payload_hash {
                Ok(ReserveOutcome::Existing(receipt.clone()))
            } else {
                Ok(ReserveOutcome::Conflict)
            };
        }
        guard.insert(key, (payload_hash, initial_receipt.clone()));
        Ok(ReserveOutcome::Reserved)
    }

    async fn update(
        &self,
        organization_id: &str,
        agent_id: &str,
        receipt: &ExecutionReceipt,
    ) -> Result<(), StoreError> {
        let mut guard = self.entries.lock().await;
        let key = (
            organization_id.to_owned(),
            agent_id.to_owned(),
            receipt.idempotency_key.clone(),
        );
        let Some((_, stored)) = guard.get_mut(&key) else {
            return Err(StoreError);
        };
        *stored = receipt.clone();
        Ok(())
    }

    async fn release(
        &self,
        organization_id: &str,
        agent_id: &str,
        idempotency_key: &str,
    ) -> Result<(), StoreError> {
        let mut guard = self.entries.lock().await;
        guard.remove(&(
            organization_id.to_owned(),
            agent_id.to_owned(),
            idempotency_key.to_owned(),
        ));
        Ok(())
    }
}

pub trait RequestAuthenticator: Send + Sync + 'static {
    fn authenticate(
        &self,
        organization_id: &str,
        agent_id: &str,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> impl Future<Output = Result<(), StatusCode>> + Send;
}

impl RequestAuthenticator for PgPool {
    async fn authenticate(
        &self,
        organization_id: &str,
        agent_id: &str,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<(), StatusCode> {
        request_auth::authenticate(self, organization_id, agent_id, method, uri, headers, body)
            .await
    }
}

impl<A: RequestAuthenticator> RequestAuthenticator for Arc<A> {
    async fn authenticate(
        &self,
        organization_id: &str,
        agent_id: &str,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<(), StatusCode> {
        (**self)
            .authenticate(organization_id, agent_id, method, uri, headers, body)
            .await
    }
}

struct ExecutionState<A, Store, P, S, Sub> {
    auth: Arc<A>,
    store: Arc<Store>,
    policy_source: Arc<P>,
    signer: Arc<S>,
    submitter: Arc<Sub>,
}

impl<A, Store, P, S, Sub> Clone for ExecutionState<A, Store, P, S, Sub> {
    fn clone(&self) -> Self {
        Self {
            auth: self.auth.clone(),
            store: self.store.clone(),
            policy_source: self.policy_source.clone(),
            signer: self.signer.clone(),
            submitter: self.submitter.clone(),
        }
    }
}

pub fn routes<A, Store, P, S, Sub, T>(
    auth: A,
    store: Store,
    policy_source: P,
    signer: S,
    submitter: Sub,
) -> Router<T>
where
    A: RequestAuthenticator,
    Store: ExecutionStore,
    P: PolicyLookup + Simulator,
    S: Signer + 'static,
    Sub: TransactionSubmitter + 'static,
{
    Router::new()
        .route(
            "/v1/organizations/{organization_id}/agents/{agent_id}/executions",
            post(execute_transaction::<A, Store, P, S, Sub>),
        )
        .with_state(ExecutionState {
            auth: Arc::new(auth),
            store: Arc::new(store),
            policy_source: Arc::new(policy_source),
            signer: Arc::new(signer),
            submitter: Arc::new(submitter),
        })
}

fn parse_idempotency_key(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all("idempotency-key").iter();
    let value = values.next()?.to_str().ok()?;
    if values.next().is_some() {
        return None;
    }
    if value.is_empty()
        || value.len() > MAX_IDEMPOTENCY_KEY_LEN
        || !value.bytes().all(|b| b.is_ascii_graphic())
    {
        return None;
    }
    Some(value)
}

pub(crate) fn payload_hash(wire: &[u8], intent: &PaymentIntent) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"tsix-execution-payload-v1");
    hash.update((wire.len() as u64).to_be_bytes());
    hash.update(wire);
    hash.update(intent.payer.0);
    hash.update(intent.source_token_account.0);
    hash.update(intent.destination_token_account.0);
    hash.update(intent.mint.0);
    hash.update(intent.amount.to_be_bytes());
    hash.update([intent.decimals]);
    hash.finalize().into()
}

fn derive_execution_id(
    organization_id: &str,
    agent_id: &str,
    idempotency_key: &str,
    payload_hash: &[u8; 32],
) -> String {
    let mut hash = Sha256::new();
    hash.update(b"tsix-execution-v1");
    hash.update((organization_id.len() as u64).to_be_bytes());
    hash.update(organization_id.as_bytes());
    hash.update((agent_id.len() as u64).to_be_bytes());
    hash.update(agent_id.as_bytes());
    hash.update((idempotency_key.len() as u64).to_be_bytes());
    hash.update(idempotency_key.as_bytes());
    hash.update(payload_hash);
    let digest = hash.finalize();
    let mut id = String::with_capacity(5 + 32);
    id.push_str("exec_");
    for byte in &digest[..16] {
        let _ = write!(&mut id, "{byte:02x}");
    }
    id
}

fn extract_signature(signed_tx: &[u8]) -> Option<String> {
    let first = *signed_tx.first()?;
    if first == 0 || first >= 0x80 || signed_tx.len() < 1 + 64 {
        return None;
    }
    let sig = &signed_tx[1..65];
    if sig.iter().all(|&b| b == 0) {
        return None;
    }
    Some(bs58::encode(sig).into_string())
}

pub(crate) struct ExecutionRequest<'a> {
    pub organization_id: &'a str,
    pub agent_id: &'a str,
    pub idempotency_key: &'a str,
    pub wire: &'a [u8],
    pub payload_hash: [u8; 32],
}

/// Executes an already-evaluated transaction under the given idempotency key.
/// Evaluation and execution are separate steps: a `Deny` verdict never invokes the signer or
/// submitter. Any ambiguous or timed-out signing or submission response persists `unresolved`
/// so retries return the unresolved receipt instead of re-submitting.
pub(crate) async fn execute_evaluated<Store, S, Sub>(
    store: &Store,
    signer: &S,
    submitter: &Sub,
    request: &ExecutionRequest<'_>,
    evaluation: &EvaluatedInspection,
) -> Result<ExecutionReceipt, StatusCode>
where
    Store: ExecutionStore,
    S: Signer,
    Sub: TransactionSubmitter,
{
    let organization_id = request.organization_id;
    let agent_id = request.agent_id;
    let idempotency_key = request.idempotency_key;
    let wire = request.wire;
    let payload_hash = request.payload_hash;
    let execution_id =
        derive_execution_id(organization_id, agent_id, idempotency_key, &payload_hash);

    if evaluation.verdict == InspectionVerdict::Deny {
        let denied = ExecutionReceipt {
            execution_id,
            idempotency_key: idempotency_key.to_owned(),
            outcome: ExecutionOutcome::Denied,
            signature: None,
            signer_activity_id: None,
            inspection_id: evaluation.inspection_id.clone(),
        };
        return match store
            .reserve(organization_id, agent_id, payload_hash, &denied)
            .await
            .map_err(|StoreError| StatusCode::SERVICE_UNAVAILABLE)?
        {
            ReserveOutcome::Reserved => Ok(denied),
            ReserveOutcome::Existing(existing) => Ok(existing),
            ReserveOutcome::Conflict => Err(StatusCode::CONFLICT),
        };
    }

    let mut receipt = ExecutionReceipt {
        execution_id,
        idempotency_key: idempotency_key.to_owned(),
        outcome: ExecutionOutcome::Unresolved,
        signature: None,
        signer_activity_id: None,
        inspection_id: evaluation.inspection_id.clone(),
    };

    match store
        .reserve(organization_id, agent_id, payload_hash, &receipt)
        .await
        .map_err(|StoreError| StatusCode::SERVICE_UNAVAILABLE)?
    {
        ReserveOutcome::Reserved => {}
        ReserveOutcome::Existing(existing) => return Ok(existing),
        ReserveOutcome::Conflict => return Err(StatusCode::CONFLICT),
    }

    let signed = match signer.sign(wire).await {
        Ok(signed) => signed,
        Err(SignerError::InvalidConfiguration | SignerError::UnexpectedIdentity) => {
            let _ = store
                .release(organization_id, agent_id, idempotency_key)
                .await;
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        Err(SignerError::InvalidTransaction) => {
            let _ = store
                .release(organization_id, agent_id, idempotency_key)
                .await;
            return Err(StatusCode::BAD_REQUEST);
        }
        Err(SignerError::Rejected) => {
            receipt.outcome = ExecutionOutcome::Denied;
            store
                .update(organization_id, agent_id, &receipt)
                .await
                .map_err(|StoreError| StatusCode::SERVICE_UNAVAILABLE)?;
            return Ok(receipt);
        }
        Err(SignerError::RequiresApproval) => {
            receipt.outcome = ExecutionOutcome::RequiresApproval;
            store
                .update(organization_id, agent_id, &receipt)
                .await
                .map_err(|StoreError| StatusCode::SERVICE_UNAVAILABLE)?;
            return Ok(receipt);
        }
        Err(SignerError::Unresolved | SignerError::InvalidResponse) => {
            receipt.outcome = ExecutionOutcome::Unresolved;
            store
                .update(organization_id, agent_id, &receipt)
                .await
                .map_err(|StoreError| StatusCode::SERVICE_UNAVAILABLE)?;
            return Ok(receipt);
        }
    };

    receipt.signer_activity_id = Some(signed.activity_id);
    receipt.signature = extract_signature(&signed.transaction);
    store
        .update(organization_id, agent_id, &receipt)
        .await
        .map_err(|StoreError| StatusCode::SERVICE_UNAVAILABLE)?;

    match submitter.submit(&signed.transaction).await {
        Ok(SubmissionOutcome::Submitted { signature }) => {
            receipt.outcome = ExecutionOutcome::Submitted;
            receipt.signature = Some(signature);
        }
        Ok(SubmissionOutcome::Confirmed { signature }) => {
            receipt.outcome = ExecutionOutcome::Confirmed;
            receipt.signature = Some(signature);
        }
        Err(SubmitError::Rejected) => {
            receipt.outcome = ExecutionOutcome::Denied;
        }
        Err(SubmitError::TimedOut | SubmitError::Ambiguous | SubmitError::InvalidConfiguration) => {
            receipt.outcome = ExecutionOutcome::Unresolved;
        }
    }

    store
        .update(organization_id, agent_id, &receipt)
        .await
        .map_err(|StoreError| StatusCode::SERVICE_UNAVAILABLE)?;

    Ok(receipt)
}

async fn execute_transaction<A, Store, P, S, Sub>(
    State(state): State<ExecutionState<A, Store, P, S, Sub>>,
    OriginalUri(uri): OriginalUri,
    Path((organization_id, agent_id)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ExecutionReceipt>, StatusCode>
where
    A: RequestAuthenticator,
    Store: ExecutionStore,
    P: PolicyLookup + Simulator,
    S: Signer + 'static,
    Sub: TransactionSubmitter + 'static,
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

    let idempotency_key = parse_idempotency_key(&headers).ok_or(StatusCode::BAD_REQUEST)?;
    let (wire, intent) = inspections::parse_request(&body).ok_or(StatusCode::BAD_REQUEST)?;
    let hash = payload_hash(&wire, &intent);

    if let Some(existing) = state
        .store
        .lookup(&organization_id, &agent_id, idempotency_key, hash)
        .await
        .map_err(|StoreError| StatusCode::SERVICE_UNAVAILABLE)?
    {
        return match existing {
            LookupOutcome::Existing(receipt) => Ok(Json(receipt)),
            LookupOutcome::Conflict => Err(StatusCode::CONFLICT),
        };
    }

    let evaluation = inspections::evaluate(
        &*state.policy_source,
        &organization_id,
        &agent_id,
        &wire,
        &intent,
    )
    .await?;

    let receipt = execute_evaluated(
        &*state.store,
        &*state.signer,
        &*state.submitter,
        &ExecutionRequest {
            organization_id: &organization_id,
            agent_id: &agent_id,
            idempotency_key,
            wire: &wire,
            payload_hash: hash,
        },
        &evaluation,
    )
    .await?;

    Ok(Json(receipt))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read as _, Write as _},
        net::{SocketAddr, TcpStream},
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    use base64::{engine::general_purpose::STANDARD, Engine};
    use ed25519_dalek::{Signer as _, SigningKey, VerifyingKey};
    use serde_json::{json, Value};
    use tokio::net::TcpListener;

    use super::*;
    use crate::{
        budget::Unavailable,
        inspection::{
            associated_token_account,
            tests::{legacy_transaction, sign, swig_wallet, transfer_checked},
            Address, MintLimit, PolicySnapshot, SwigBinding, TOKEN_PROGRAM,
        },
        inspections::{AgentPolicy, PolicyAt},
        request_auth::Proof,
        swig::decode_sign_v2,
    };

    const PAYER: Address = Address([0x11; 32]);
    const DESTINATION: Address = Address([0x13; 32]);
    const MINT: Address = Address([0x14; 32]);
    const SWIG_ACCOUNT: Address = Address([0x15; 32]);
    const TOKEN_OWNER: Address = Address([0x16; 32]);
    const RENT: u64 = 2_039_280;

    fn b58(address: Address) -> String {
        bs58::encode(address.0).into_string()
    }

    fn swig_source_account() -> Address {
        let wallet = swig_wallet(SWIG_ACCOUNT);
        associated_token_account(wallet, TOKEN_PROGRAM, MINT).unwrap()
    }

    fn unsigned_transfer_wire(amount: u64) -> Vec<u8> {
        let wallet = swig_wallet(SWIG_ACCOUNT);
        let source = swig_source_account();
        let inner = transfer_checked(TOKEN_PROGRAM, source, MINT, DESTINATION, wallet, amount);
        let ix = sign(SWIG_ACCOUNT, wallet, PAYER, 1, &[inner]);
        legacy_transaction(PAYER, &[ix])
    }

    fn request_body(amount: u64) -> String {
        let wire = unsigned_transfer_wire(amount);
        let source = swig_source_account();
        json!({
            "transaction": STANDARD.encode(wire),
            "intent": {
                "payer": b58(PAYER),
                "source_token_account": b58(source),
                "destination_token_account": b58(DESTINATION),
                "mint": b58(MINT),
                "amount": amount.to_string(),
                "decimals": 6,
            },
        })
        .to_string()
    }

    fn token_account_data(mint: Address, owner: Address, amount: u64) -> String {
        let mut data = vec![0u8; 165];
        data[..32].copy_from_slice(&mint.0);
        data[32..64].copy_from_slice(&owner.0);
        data[64..72].copy_from_slice(&amount.to_le_bytes());
        data[108] = 1;
        STANDARD.encode(data)
    }

    struct StubPolicyAndSim {
        limit: u64,
        revoked: bool,
    }

    impl PolicyLookup for StubPolicyAndSim {
        async fn policy(
            &self,
            _organization_id: &str,
            _agent_id: &str,
        ) -> Result<Option<PolicyAt>, Unavailable> {
            let policy = if self.revoked {
                AgentPolicy::Revoked
            } else {
                AgentPolicy::Active(PolicySnapshot {
                    mints: vec![MintLimit {
                        mint: MINT,
                        per_payment_limit: self.limit,
                    }],
                    max_priority_fee_lamports: 100_000,
                })
            };
            Ok(Some(PolicyAt {
                as_of_slot: 412_000_017,
                policy,
                binding: SwigBinding {
                    account: SWIG_ACCOUNT,
                    role_id: 1,
                    authority: PAYER,
                },
            }))
        }
    }

    impl Simulator for StubPolicyAndSim {
        async fn simulate(
            &self,
            wire: &[u8],
            accounts: [Address; 2],
        ) -> Result<Value, Unavailable> {
            let decoded = crate::inspection::decode_transaction(wire).map_err(|_| Unavailable)?;
            let ix = decoded.message.instructions.first().ok_or(Unavailable)?;
            let sign_v2 = decode_sign_v2(&ix.data).map_err(|_| Unavailable)?;
            let inner = sign_v2.instructions.first().ok_or(Unavailable)?;
            let amount = u64::from_le_bytes(inner.data[1..9].try_into().map_err(|_| Unavailable)?);
            let source_index = decoded
                .message
                .account_keys
                .iter()
                .position(|key| *key == accounts[0])
                .ok_or(Unavailable)?;
            let dest_index = decoded
                .message
                .account_keys
                .iter()
                .position(|key| *key == accounts[1])
                .ok_or(Unavailable)?;
            let source_before = 10_000_000u64;
            let dest_before = 500_000u64;
            let source_after = source_before.checked_sub(amount).ok_or(Unavailable)?;
            let dest_after = dest_before.checked_add(amount).ok_or(Unavailable)?;
            let lamports = vec![RENT; decoded.message.account_keys.len()];
            Ok(json!({
                "err": null,
                "preBalances": lamports,
                "preTokenBalances": [
                    {
                        "accountIndex": source_index,
                        "mint": b58(MINT),
                        "owner": b58(TOKEN_OWNER),
                        "programId": b58(TOKEN_PROGRAM),
                        "uiTokenAmount": { "amount": source_before.to_string(), "decimals": 6 }
                    },
                    {
                        "accountIndex": dest_index,
                        "mint": b58(MINT),
                        "owner": b58(TOKEN_OWNER),
                        "programId": b58(TOKEN_PROGRAM),
                        "uiTokenAmount": { "amount": dest_before.to_string(), "decimals": 6 }
                    }
                ],
                "accounts": [
                    {
                        "lamports": RENT,
                        "owner": b58(TOKEN_PROGRAM),
                        "data": [token_account_data(MINT, TOKEN_OWNER, source_after), "base64"]
                    },
                    {
                        "lamports": RENT,
                        "owner": b58(TOKEN_PROGRAM),
                        "data": [token_account_data(MINT, TOKEN_OWNER, dest_after), "base64"]
                    }
                ]
            }))
        }
    }

    enum MockSignerMode {
        Succeed { sig_byte: u8, activity_id: String },
        Fail(SignerError),
    }

    struct MockSigner {
        mode: MockSignerMode,
        calls: AtomicUsize,
    }

    impl MockSigner {
        fn ok(sig_byte: u8, activity_id: &str) -> Self {
            Self {
                mode: MockSignerMode::Succeed {
                    sig_byte,
                    activity_id: activity_id.to_owned(),
                },
                calls: AtomicUsize::new(0),
            }
        }

        fn err(error: SignerError) -> Self {
            Self {
                mode: MockSignerMode::Fail(error),
                calls: AtomicUsize::new(0),
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl Signer for MockSigner {
        async fn sign(&self, transaction: &[u8]) -> Result<SignedTransaction, SignerError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.mode {
                MockSignerMode::Succeed {
                    sig_byte,
                    activity_id,
                } => {
                    let mut signed = transaction.to_vec();
                    if signed.len() >= 65 {
                        signed[1..65].fill(*sig_byte);
                    }
                    Ok(SignedTransaction {
                        transaction: signed,
                        activity_id: activity_id.clone(),
                    })
                }
                MockSignerMode::Fail(error) => Err(*error),
            }
        }
    }

    enum MockSubmitMode {
        Submitted(String),
        Confirmed(String),
        Fail(SubmitError),
    }

    struct MockSubmitter {
        mode: MockSubmitMode,
        calls: AtomicUsize,
    }

    impl MockSubmitter {
        fn submitted(signature: &str) -> Self {
            Self {
                mode: MockSubmitMode::Submitted(signature.to_owned()),
                calls: AtomicUsize::new(0),
            }
        }

        fn confirmed(signature: &str) -> Self {
            Self {
                mode: MockSubmitMode::Confirmed(signature.to_owned()),
                calls: AtomicUsize::new(0),
            }
        }

        fn err(error: SubmitError) -> Self {
            Self {
                mode: MockSubmitMode::Fail(error),
                calls: AtomicUsize::new(0),
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl TransactionSubmitter for MockSubmitter {
        async fn submit(&self, _signed_tx: &[u8]) -> Result<SubmissionOutcome, SubmitError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.mode {
                MockSubmitMode::Submitted(sig) => {
                    Ok(SubmissionOutcome::Submitted {
                        signature: sig.clone(),
                    })
                }
                MockSubmitMode::Confirmed(sig) => {
                    Ok(SubmissionOutcome::Confirmed {
                        signature: sig.clone(),
                    })
                }
                MockSubmitMode::Fail(err) => Err(*err),
            }
        }
    }

    struct TestAuth {
        expected_org: String,
        expected_agent: String,
        verifying_key: VerifyingKey,
    }

    impl RequestAuthenticator for TestAuth {
        async fn authenticate(
            &self,
            organization_id: &str,
            agent_id: &str,
            method: &Method,
            uri: &Uri,
            headers: &HeaderMap,
            body: &[u8],
        ) -> Result<(), StatusCode> {
            if organization_id != self.expected_org || agent_id != self.expected_agent {
                return Err(StatusCode::UNAUTHORIZED);
            }
            let proof = Proof::from_headers(headers).ok_or(StatusCode::UNAUTHORIZED)?;
            if !proof.verify(&self.verifying_key, method, uri, body) {
                return Err(StatusCode::UNAUTHORIZED);
            }
            Ok(())
        }
    }

    fn signed_headers(
        key: &SigningKey,
        path: &str,
        body: &str,
        nonce: &str,
        idempotency_key: Option<&str>,
    ) -> String {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let hash = Sha256::digest(body.as_bytes());
        let canonical = format!("tsix-agent-request-v1\nPOST\n{path}\n{hash:x}\n{seconds}\n{nonce}");
        let signature = bs58::encode(key.sign(canonical.as_bytes()).to_bytes()).into_string();
        let mut headers = format!(
            "Content-Type: application/json\r\nX-TSIX-Timestamp: {seconds}\r\nX-TSIX-Nonce: {nonce}\r\nX-TSIX-Signature: {signature}\r\n"
        );
        if let Some(idem) = idempotency_key {
            headers.push_str(&format!("Idempotency-Key: {idem}\r\n"));
        }
        headers
    }

    async fn exchange(addr: SocketAddr, path: &str, headers: &str, body: &str) -> (u16, String) {
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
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
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        let status = head
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        (status, body.to_owned())
    }

    async fn spawn_execution_server<S, Sub>(
        key: &SigningKey,
        policy: StubPolicyAndSim,
        signer: Arc<S>,
        submitter: Arc<Sub>,
    ) -> (SocketAddr, tokio::task::JoinHandle<()>)
    where
        S: Signer + 'static,
        Sub: TransactionSubmitter + 'static,
    {
        let auth = TestAuth {
            expected_org: "acme".into(),
            expected_agent: "worker".into(),
            verifying_key: key.verifying_key(),
        };
        let store = InMemoryExecutionStore::default();
        let router: Router<()> = routes(auth, store, policy, signer, submitter);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (addr, server)
    }

    #[tokio::test]
    async fn duplicate_idempotency_key_returns_same_signature_without_resigning() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let signer = Arc::new(MockSigner::ok(0x42, "act_123"));
        let submitter = Arc::new(MockSubmitter::submitted("5eykt4UsFv8P8NJdTREpY1vzqKqZKvdp"));
        let (addr, server) = spawn_execution_server(
            &key,
            StubPolicyAndSim {
                limit: 1_000_000,
                revoked: false,
            },
            signer.clone(),
            submitter.clone(),
        )
        .await;

        let path = "/v1/organizations/acme/agents/worker/executions";
        let body = request_body(250_000);

        let (status1, raw1) = exchange(
            addr,
            path,
            &signed_headers(&key, path, &body, "nonce_exec_000001", Some("idem-key-1")),
            &body,
        )
        .await;
        assert_eq!(status1, 200);
        let receipt1: ExecutionReceipt = serde_json::from_str(&raw1).unwrap();
        assert_eq!(receipt1.outcome, ExecutionOutcome::Submitted);
        assert_eq!(
            receipt1.signature.as_deref(),
            Some("5eykt4UsFv8P8NJdTREpY1vzqKqZKvdp")
        );
        assert_eq!(receipt1.signer_activity_id.as_deref(), Some("act_123"));
        assert_eq!(receipt1.idempotency_key, "idem-key-1");
        assert!(receipt1.execution_id.starts_with("exec_"));
        assert!(receipt1.inspection_id.starts_with("insp_"));

        let (status2, raw2) = exchange(
            addr,
            path,
            &signed_headers(&key, path, &body, "nonce_exec_000002", Some("idem-key-1")),
            &body,
        )
        .await;
        assert_eq!(status2, 200);
        let receipt2: ExecutionReceipt = serde_json::from_str(&raw2).unwrap();
        assert_eq!(receipt1, receipt2);
        assert_eq!(signer.calls(), 1);
        assert_eq!(submitter.calls(), 1);

        server.abort();
    }

    #[tokio::test]
    async fn reused_idempotency_key_with_different_payload_returns_conflict() {
        let key = SigningKey::from_bytes(&[8; 32]);
        let signer = Arc::new(MockSigner::ok(0x43, "act_456"));
        let submitter = Arc::new(MockSubmitter::confirmed("3confirmedSig1111111111111111111"));
        let (addr, server) = spawn_execution_server(
            &key,
            StubPolicyAndSim {
                limit: 1_000_000,
                revoked: false,
            },
            signer.clone(),
            submitter.clone(),
        )
        .await;

        let path = "/v1/organizations/acme/agents/worker/executions";
        let body1 = request_body(100_000);
        let body2 = request_body(200_000);

        let (status1, raw1) = exchange(
            addr,
            path,
            &signed_headers(&key, path, &body1, "nonce_conf_000001", Some("idem-conflict")),
            &body1,
        )
        .await;
        assert_eq!(status1, 200);
        let receipt: ExecutionReceipt = serde_json::from_str(&raw1).unwrap();
        assert_eq!(receipt.outcome, ExecutionOutcome::Confirmed);

        let (status2, _) = exchange(
            addr,
            path,
            &signed_headers(&key, path, &body2, "nonce_conf_000002", Some("idem-conflict")),
            &body2,
        )
        .await;
        assert_eq!(status2, 409);
        assert_eq!(signer.calls(), 1);
        assert_eq!(submitter.calls(), 1);

        server.abort();
    }

    #[tokio::test]
    async fn timed_out_submitter_returns_unresolved_and_retry_does_not_resubmit() {
        let key = SigningKey::from_bytes(&[9; 32]);
        let signer = Arc::new(MockSigner::ok(0x55, "act_timeout"));
        let submitter = Arc::new(MockSubmitter::err(SubmitError::TimedOut));
        let (addr, server) = spawn_execution_server(
            &key,
            StubPolicyAndSim {
                limit: 1_000_000,
                revoked: false,
            },
            signer.clone(),
            submitter.clone(),
        )
        .await;

        let path = "/v1/organizations/acme/agents/worker/executions";
        let body = request_body(50_000);

        let (status1, raw1) = exchange(
            addr,
            path,
            &signed_headers(&key, path, &body, "nonce_tout_000001", Some("idem-timeout")),
            &body,
        )
        .await;
        assert_eq!(status1, 200);
        assert!(
            !raw1.contains("failed"),
            "timed-out receipt must never report failed: {raw1}"
        );
        let receipt1: ExecutionReceipt = serde_json::from_str(&raw1).unwrap();
        assert_eq!(receipt1.outcome, ExecutionOutcome::Unresolved);
        assert_eq!(receipt1.signer_activity_id.as_deref(), Some("act_timeout"));
        assert_eq!(
            receipt1.signature.as_deref(),
            Some(bs58::encode([0x55u8; 64]).into_string().as_str())
        );

        let (status2, raw2) = exchange(
            addr,
            path,
            &signed_headers(&key, path, &body, "nonce_tout_000002", Some("idem-timeout")),
            &body,
        )
        .await;
        assert_eq!(status2, 200);
        let receipt2: ExecutionReceipt = serde_json::from_str(&raw2).unwrap();
        assert_eq!(receipt1, receipt2);
        assert_eq!(signer.calls(), 1);
        assert_eq!(submitter.calls(), 1);

        server.abort();
    }

    #[tokio::test]
    async fn unresolved_signer_returns_unresolved_and_retry_does_not_resign() {
        let key = SigningKey::from_bytes(&[10; 32]);
        let signer = Arc::new(MockSigner::err(SignerError::Unresolved));
        let submitter = Arc::new(MockSubmitter::submitted("never_called"));
        let (addr, server) = spawn_execution_server(
            &key,
            StubPolicyAndSim {
                limit: 1_000_000,
                revoked: false,
            },
            signer.clone(),
            submitter.clone(),
        )
        .await;

        let path = "/v1/organizations/acme/agents/worker/executions";
        let body = request_body(50_000);

        let (status1, raw1) = exchange(
            addr,
            path,
            &signed_headers(
                &key,
                path,
                &body,
                "nonce_unres_00001",
                Some("idem-signer-unres"),
            ),
            &body,
        )
        .await;
        assert_eq!(status1, 200);
        let receipt1: ExecutionReceipt = serde_json::from_str(&raw1).unwrap();
        assert_eq!(receipt1.outcome, ExecutionOutcome::Unresolved);
        assert_eq!(receipt1.signature, None);
        assert_eq!(submitter.calls(), 0);

        let (status2, raw2) = exchange(
            addr,
            path,
            &signed_headers(
                &key,
                path,
                &body,
                "nonce_unres_00002",
                Some("idem-signer-unres"),
            ),
            &body,
        )
        .await;
        assert_eq!(status2, 200);
        let receipt2: ExecutionReceipt = serde_json::from_str(&raw2).unwrap();
        assert_eq!(receipt1, receipt2);
        assert_eq!(signer.calls(), 1);
        assert_eq!(submitter.calls(), 0);

        server.abort();
    }

    #[tokio::test]
    async fn denied_inspection_blocks_signing_and_returns_denied_receipt() {
        let key = SigningKey::from_bytes(&[11; 32]);
        let signer = Arc::new(MockSigner::ok(0x99, "act_should_not_run"));
        let submitter = Arc::new(MockSubmitter::submitted("sig_should_not_run"));
        let (addr, server) = spawn_execution_server(
            &key,
            StubPolicyAndSim {
                limit: 100_000,
                revoked: false,
            },
            signer.clone(),
            submitter.clone(),
        )
        .await;

        let path = "/v1/organizations/acme/agents/worker/executions";
        let body = request_body(500_000);

        let (status, raw) = exchange(
            addr,
            path,
            &signed_headers(&key, path, &body, "nonce_deny_000001", Some("idem-denied")),
            &body,
        )
        .await;
        assert_eq!(status, 200);
        let receipt: ExecutionReceipt = serde_json::from_str(&raw).unwrap();
        assert_eq!(receipt.outcome, ExecutionOutcome::Denied);
        assert_eq!(receipt.signature, None);
        assert_eq!(receipt.signer_activity_id, None);
        assert!(receipt.inspection_id.starts_with("insp_"));
        assert_eq!(signer.calls(), 0);
        assert_eq!(submitter.calls(), 0);

        server.abort();
    }

    #[tokio::test]
    async fn missing_idempotency_key_and_missing_auth_are_rejected() {
        let key = SigningKey::from_bytes(&[12; 32]);
        let signer = Arc::new(MockSigner::ok(0x11, "act_noop"));
        let submitter = Arc::new(MockSubmitter::submitted("sig_noop"));
        let (addr, server) = spawn_execution_server(
            &key,
            StubPolicyAndSim {
                limit: 1_000_000,
                revoked: false,
            },
            signer.clone(),
            submitter.clone(),
        )
        .await;

        let path = "/v1/organizations/acme/agents/worker/executions";
        let body = request_body(50_000);

        let (unauth_status, _) = exchange(
            addr,
            path,
            "Content-Type: application/json\r\nIdempotency-Key: idem-unauth\r\n",
            &body,
        )
        .await;
        assert_eq!(unauth_status, 401);

        let (missing_key_status, _) = exchange(
            addr,
            path,
            &signed_headers(&key, path, &body, "nonce_nokey_00001", None),
            &body,
        )
        .await;
        assert_eq!(missing_key_status, 400);
        assert_eq!(signer.calls(), 0);
        assert_eq!(submitter.calls(), 0);

        server.abort();
    }

    #[tokio::test]
    async fn signer_requires_approval_persists_requires_approval_without_submitting() {
        let store = InMemoryExecutionStore::default();
        let signer = MockSigner::err(SignerError::RequiresApproval);
        let submitter = MockSubmitter::submitted("sig_never");
        let wire = unsigned_transfer_wire(50_000);
        let (_, intent) = inspections::parse_request(request_body(50_000).as_bytes()).unwrap();
        let hash = payload_hash(&wire, &intent);
        let evaluation = EvaluatedInspection {
            inspection_id: "insp_approval_test".into(),
            verdict: InspectionVerdict::Allow,
            reasons: Vec::new(),
            as_of_slot: 412_000_017,
        };

        let request = ExecutionRequest {
            organization_id: "acme",
            agent_id: "worker",
            idempotency_key: "idem-approval",
            wire: &wire,
            payload_hash: hash,
        };
        let receipt = execute_evaluated(&store, &signer, &submitter, &request, &evaluation)
            .await
            .unwrap();

        assert_eq!(receipt.outcome, ExecutionOutcome::RequiresApproval);
        assert_eq!(receipt.signature, None);
        assert_eq!(receipt.inspection_id, "insp_approval_test");
        assert_eq!(signer.calls(), 1);
        assert_eq!(submitter.calls(), 0);

        let replayed = execute_evaluated(&store, &signer, &submitter, &request, &evaluation)
            .await
            .unwrap();
        assert_eq!(replayed, receipt);
        assert_eq!(signer.calls(), 1);
    }

    #[tokio::test]
    async fn signer_and_submitter_error_mappings_are_fail_closed() {
        let wire = unsigned_transfer_wire(50_000);
        let (_, intent) = inspections::parse_request(request_body(50_000).as_bytes()).unwrap();
        let hash = payload_hash(&wire, &intent);
        let evaluation = EvaluatedInspection {
            inspection_id: "insp_errors".into(),
            verdict: InspectionVerdict::Allow,
            reasons: Vec::new(),
            as_of_slot: 412_000_017,
        };

        for (signer_err, expected) in [
            (SignerError::UnexpectedIdentity, Err(StatusCode::SERVICE_UNAVAILABLE)),
            (SignerError::InvalidTransaction, Err(StatusCode::BAD_REQUEST)),
            (SignerError::Rejected, Ok(ExecutionOutcome::Denied)),
            (SignerError::InvalidResponse, Ok(ExecutionOutcome::Unresolved)),
        ] {
            let store = InMemoryExecutionStore::default();
            let signer = MockSigner::err(signer_err);
            let submitter = MockSubmitter::submitted("never");
            let req = ExecutionRequest {
                organization_id: "acme",
                agent_id: "worker",
                idempotency_key: "idem-signer-err",
                wire: &wire,
                payload_hash: hash,
            };
            let result = execute_evaluated(&store, &signer, &submitter, &req, &evaluation).await;
            match expected {
                Ok(outcome) => assert_eq!(result.unwrap().outcome, outcome),
                Err(status) => assert_eq!(result.unwrap_err(), status),
            }
            assert_eq!(submitter.calls(), 0);
        }

        for (submit_err, expected_outcome) in [
            (SubmitError::Rejected, ExecutionOutcome::Denied),
            (SubmitError::Ambiguous, ExecutionOutcome::Unresolved),
        ] {
            let store = InMemoryExecutionStore::default();
            let signer = MockSigner::ok(0x77, "act_sub_err");
            let submitter = MockSubmitter::err(submit_err);
            let req = ExecutionRequest {
                organization_id: "acme",
                agent_id: "worker",
                idempotency_key: "idem-submit-err",
                wire: &wire,
                payload_hash: hash,
            };
            let receipt = execute_evaluated(&store, &signer, &submitter, &req, &evaluation)
                .await
                .unwrap();
            assert_eq!(receipt.outcome, expected_outcome);
            assert_eq!(receipt.signer_activity_id.as_deref(), Some("act_sub_err"));
        }
    }
}
