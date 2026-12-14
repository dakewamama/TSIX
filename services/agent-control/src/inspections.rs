use std::{future::Future, sync::Arc};

use axum::{
    body::Bytes,
    extract::{OriginalUri, Path, State},
    http::{HeaderMap, Method, StatusCode},
    routing::post,
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use sqlx_postgres::PgPool;
use utoipa::ToSchema;

use crate::{
    budget::{MirrorBudget, Unavailable},
    inspection::{
        decode_transaction, inspect, Address, DenyReason, PaymentIntent, PolicySnapshot,
        SwigBinding, Verdict,
    },
    policy_mirror::{PolicySource, Read, Refusal, WatermarkSource},
    request_auth::{authenticate, decode_base58},
    simulation::{self, Expected, Rejection, SimulationDenial, Simulator},
};

/// The agent's policy as the inspector sees it. A revoked role or closed account denies every
/// transaction.
pub enum AgentPolicy {
    Active(PolicySnapshot),
    Revoked,
    Closed,
}

pub struct PolicyAt {
    pub as_of_slot: u64,
    pub policy: AgentPolicy,
    /// The Swig account and role the policy was read from. A `SignV2` must act for exactly these.
    pub binding: SwigBinding,
}

/// Policy read model for inspections, keyed by organization and agent.
pub trait PolicyLookup: Send + Sync + 'static {
    fn policy(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> impl Future<Output = Result<Option<PolicyAt>, Unavailable>> + Send;
}

/// `None` is a service without a configured policy source; every read is unavailable.
impl<S: PolicyLookup> PolicyLookup for Option<S> {
    async fn policy(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> Result<Option<PolicyAt>, Unavailable> {
        match self {
            Some(source) => source.policy(organization_id, agent_id).await,
            None => Err(Unavailable),
        }
    }
}

impl<S: PolicyLookup> PolicyLookup for Arc<S> {
    async fn policy(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> Result<Option<PolicyAt>, Unavailable> {
        (**self).policy(organization_id, agent_id).await
    }
}

impl<S> PolicyLookup for MirrorBudget<S>
where
    S: PolicySource + WatermarkSource + Send + Sync + 'static,
{
    async fn policy(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> Result<Option<PolicyAt>, Unavailable> {
        let Some((account, role)) = self.binding(organization_id, agent_id) else {
            return Ok(None);
        };
        let Some(reads) = self.read_chain(organization_id, agent_id).await? else {
            return Ok(None);
        };
        let binding = SwigBinding {
            account,
            role_id: role.role_id,
            authority: role.authority,
        };
        policy_from_chain(&reads, binding).map(Some)
    }
}

/// Fails closed: an unavailable read or an inconsistent record is never inspected against. The
/// agent's per-payment limit for each mint is capped by every ancestor's authorized limit, and a
/// mint no ancestor allows is dropped. A revoked or closed ancestor revokes the child.
fn policy_from_chain(reads: &[Read], binding: SwigBinding) -> Result<PolicyAt, Unavailable> {
    let mut as_of_slot = snapshot_slot(&reads[0])?;
    let mut policy = match reads[0].authorize() {
        Ok(snapshot) => snapshot,
        Err(Refusal::Revoked) => {
            return Ok(PolicyAt {
                as_of_slot,
                policy: AgentPolicy::Revoked,
                binding,
            })
        }
        Err(Refusal::Closed) => {
            return Ok(PolicyAt {
                as_of_slot,
                policy: AgentPolicy::Closed,
                binding,
            })
        }
        Err(_) => return Err(Unavailable),
    };
    for ancestor in &reads[1..] {
        as_of_slot = as_of_slot.min(snapshot_slot(ancestor)?);
        let limits = match ancestor.authorize() {
            Ok(snapshot) => snapshot,
            Err(Refusal::Revoked | Refusal::Closed) => {
                return Ok(PolicyAt {
                    as_of_slot,
                    policy: AgentPolicy::Revoked,
                    binding,
                })
            }
            Err(_) => return Err(Unavailable),
        };
        policy.mints.retain_mut(|limit| {
            match limits
                .mints
                .iter()
                .find(|ancestor| ancestor.mint == limit.mint)
            {
                Some(ancestor) => {
                    limit.per_payment_limit =
                        limit.per_payment_limit.min(ancestor.per_payment_limit);
                    true
                }
                None => false,
            }
        });
    }
    Ok(PolicyAt {
        as_of_slot,
        policy: AgentPolicy::Active(policy),
        binding,
    })
}

fn snapshot_slot(read: &Read) -> Result<u64, Unavailable> {
    match read {
        Read::Mirror { snapshot, .. } | Read::Rpc { snapshot, .. } => Ok(snapshot.slot.0),
        Read::Unavailable { .. } => Err(Unavailable),
    }
}

/// The payment the agent declares. Every field must match the transaction exactly.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeclaredPayment {
    /// Fee payer. For a direct transfer, also its authority; for a Swig SignV2, the agent's bound Swig role authority.
    #[schema(pattern = "^[1-9A-HJ-NP-Za-km-z]{32,44}$")]
    payer: String,
    /// Token account the transfer debits. For a Swig SignV2, the Swig wallet's associated token account for the mint.
    #[schema(pattern = "^[1-9A-HJ-NP-Za-km-z]{32,44}$")]
    source_token_account: String,
    /// Token account the transfer credits.
    #[schema(pattern = "^[1-9A-HJ-NP-Za-km-z]{32,44}$")]
    destination_token_account: String,
    /// Token mint of the transfer.
    #[schema(pattern = "^[1-9A-HJ-NP-Za-km-z]{32,44}$")]
    mint: String,
    /// Amount in integer base units of the mint.
    #[schema(pattern = "^(0|[1-9][0-9]{0,19})$")]
    amount: String,
    /// Decimals of the mint.
    #[schema(minimum = 0, maximum = 255)]
    decimals: u8,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectTransaction {
    /// Unsigned or signed wire transaction, legacy or version 0, in standard base64. Signatures are not checked.
    #[schema(max_length = 1644)]
    transaction: String,
    intent: DeclaredPayment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum InspectionVerdict {
    Allow,
    Deny,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DenialCode {
    UnknownProgram,
    ProgramFromLookupTable,
    AccountFromLookupTable,
    UnsupportedTokenInstruction,
    UncheckedTransfer,
    UnsupportedComputeBudgetInstruction,
    DuplicateComputeBudgetInstruction,
    PriorityFeeAboveCap,
    FeePayerMismatch,
    MalformedInstruction,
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
    PolicyRevoked,
    PolicyClosed,
    UnsupportedSwigInstruction,
    SwigAccountMismatch,
    SwigWalletMismatch,
    SwigRoleMismatch,
    SwigAuthorityMismatch,
    SwigInnerInstructionCount,
    UnknownInnerProgram,
    SwigTransferAuthorityMismatch,
    SwigSourceMismatch,
    PayerNotAgentAuthority,
    IntentSourceNotSwigTokenAccount,
    SwigRequired,
    SimulationFailed,
    SimulationAccountMissing,
    SimulationAccountUndecodable,
    SimulationAccountChanged,
    SourceDeltaMismatch,
    DestinationDeltaMismatch,
}

#[derive(Serialize, ToSchema)]
pub struct InspectionDenial {
    #[schema(inline)]
    code: DenialCode,
    /// Index of the instruction that caused the denial, when one did.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    instruction: Option<u32>,
    /// Program the instruction invokes, for `unknown_program`, or the program a Swig SignV2 wraps, for `unknown_inner_program`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false, pattern = "^[1-9A-HJ-NP-Za-km-z]{32,44}$")]
    program: Option<String>,
    /// For `simulation_failed`: the runtime error name in snake case, or `custom_<code>` for a program's custom error. Simulation logs are never returned.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false, pattern = "^[a-z][a-z0-9_]{0,63}$")]
    simulation_error: Option<String>,
}

impl InspectionDenial {
    fn new(code: DenialCode) -> Self {
        Self {
            code,
            instruction: None,
            program: None,
            simulation_error: None,
        }
    }

    fn at(code: DenialCode, instruction: usize) -> Self {
        Self {
            instruction: u32::try_from(instruction).ok(),
            ..Self::new(code)
        }
    }

    fn from_simulation(denial: SimulationDenial) -> Self {
        use DenialCode as C;
        match denial {
            SimulationDenial::Failed { instruction, error } => Self {
                instruction: instruction.and_then(|index| u32::try_from(index).ok()),
                simulation_error: Some(error),
                ..Self::new(C::SimulationFailed)
            },
            SimulationDenial::AccountMissing => Self::new(C::SimulationAccountMissing),
            SimulationDenial::AccountUndecodable => Self::new(C::SimulationAccountUndecodable),
            SimulationDenial::AccountChanged => Self::new(C::SimulationAccountChanged),
            SimulationDenial::SourceDeltaMismatch => Self::new(C::SourceDeltaMismatch),
            SimulationDenial::DestinationDeltaMismatch => Self::new(C::DestinationDeltaMismatch),
        }
    }

    fn from_reason(reason: DenyReason) -> Self {
        use DenialCode as C;
        match reason {
            DenyReason::UnknownProgram {
                instruction,
                program,
            } => Self {
                program: Some(bs58::encode(program.0).into_string()),
                ..Self::at(C::UnknownProgram, instruction)
            },
            DenyReason::ProgramFromLookupTable { instruction } => {
                Self::at(C::ProgramFromLookupTable, instruction)
            }
            DenyReason::AccountFromLookupTable { instruction } => {
                Self::at(C::AccountFromLookupTable, instruction)
            }
            DenyReason::UnsupportedTokenInstruction { instruction, .. } => {
                Self::at(C::UnsupportedTokenInstruction, instruction)
            }
            DenyReason::UncheckedTransfer { instruction } => {
                Self::at(C::UncheckedTransfer, instruction)
            }
            DenyReason::UnsupportedComputeBudgetInstruction { instruction, .. } => {
                Self::at(C::UnsupportedComputeBudgetInstruction, instruction)
            }
            DenyReason::DuplicateComputeBudgetInstruction { instruction } => {
                Self::at(C::DuplicateComputeBudgetInstruction, instruction)
            }
            DenyReason::MalformedInstruction { instruction } => {
                Self::at(C::MalformedInstruction, instruction)
            }
            DenyReason::PriorityFeeAboveCap => Self::new(C::PriorityFeeAboveCap),
            DenyReason::FeePayerMismatch => Self::new(C::FeePayerMismatch),
            DenyReason::NoTransfer => Self::new(C::NoTransfer),
            DenyReason::MultipleTransfers => Self::new(C::MultipleTransfers),
            DenyReason::SourceMismatch => Self::new(C::SourceMismatch),
            DenyReason::DestinationMismatch => Self::new(C::DestinationMismatch),
            DenyReason::AuthorityMismatch => Self::new(C::AuthorityMismatch),
            DenyReason::MintMismatch => Self::new(C::MintMismatch),
            DenyReason::DecimalsMismatch => Self::new(C::DecimalsMismatch),
            DenyReason::AmountMismatch => Self::new(C::AmountMismatch),
            DenyReason::MintNotAllowed => Self::new(C::MintNotAllowed),
            DenyReason::AmountAboveLimit => Self::new(C::AmountAboveLimit),
            DenyReason::UnsupportedSwigInstruction { instruction, .. } => {
                Self::at(C::UnsupportedSwigInstruction, instruction)
            }
            DenyReason::SwigAccountMismatch => Self::new(C::SwigAccountMismatch),
            DenyReason::SwigWalletMismatch => Self::new(C::SwigWalletMismatch),
            DenyReason::SwigRoleMismatch => Self::new(C::SwigRoleMismatch),
            DenyReason::SwigAuthorityMismatch => Self::new(C::SwigAuthorityMismatch),
            DenyReason::SwigInnerInstructionCount { instruction } => {
                Self::at(C::SwigInnerInstructionCount, instruction)
            }
            DenyReason::UnknownInnerProgram {
                instruction,
                program,
            } => Self {
                program: Some(bs58::encode(program.0).into_string()),
                ..Self::at(C::UnknownInnerProgram, instruction)
            },
            DenyReason::SwigTransferAuthorityMismatch => {
                Self::new(C::SwigTransferAuthorityMismatch)
            }
            DenyReason::SwigSourceMismatch => Self::new(C::SwigSourceMismatch),
            DenyReason::PayerNotAgentAuthority => Self::new(C::PayerNotAgentAuthority),
            DenyReason::IntentSourceNotSwigTokenAccount => {
                Self::new(C::IntentSourceNotSwigTokenAccount)
            }
            DenyReason::SwigRequired => Self::new(C::SwigRequired),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct TransactionInspection {
    organization_id: String,
    agent_id: String,
    #[schema(inline)]
    verdict: InspectionVerdict,
    /// Why the transaction is denied. Empty when it is allowed.
    reasons: Vec<InspectionDenial>,
    /// Slot of the policy snapshot the transaction was checked against. On-chain state stays authoritative.
    #[schema(pattern = "^(0|[1-9][0-9]{0,19})$")]
    as_of_slot: String,
}

struct InspectionState<S> {
    db: PgPool,
    source: Arc<S>,
}

impl<S> Clone for InspectionState<S> {
    fn clone(&self) -> Self {
        Self {
            db: self.db.clone(),
            source: self.source.clone(),
        }
    }
}

pub fn routes<S: PolicyLookup + Simulator, T>(db: PgPool, source: S) -> Router<T> {
    Router::new()
        .route(
            "/v1/organizations/{organization_id}/agents/{agent_id}/inspections",
            post(inspect_transaction::<S>),
        )
        .with_state(InspectionState {
            db,
            source: Arc::new(source),
        })
}

pub(crate) fn parse_amount(text: &str) -> Option<u64> {
    let canonical =
        text.bytes().all(|b| b.is_ascii_digit()) && !(text.len() > 1 && text.starts_with('0'));
    canonical.then(|| text.parse().ok()).flatten()
}

/// The decoded wire bytes and intent, or `None` for a body that is not a well-formed request.
pub(crate) fn parse_request(body: &[u8]) -> Option<(Vec<u8>, PaymentIntent)> {
    let request: InspectTransaction = serde_json::from_slice(body).ok()?;
    let wire = STANDARD.decode(&request.transaction).ok()?;
    decode_transaction(&wire).ok()?;
    let intent = request.intent;
    let address = |text: &str| decode_base58::<32>(text).map(Address);
    let intent = PaymentIntent {
        payer: address(&intent.payer)?,
        source_token_account: address(&intent.source_token_account)?,
        destination_token_account: address(&intent.destination_token_account)?,
        mint: address(&intent.mint)?,
        amount: parse_amount(&intent.amount)?,
        decimals: intent.decimals,
    };
    Some((wire, intent))
}

/// What the pure inspector decided: a denial, or a transfer that must still pass simulation.
enum Stage {
    Denied(InspectionDenial),
    Simulate(Expected),
}

fn verdict(wire: &[u8], intent: &PaymentIntent, policy: &PolicyAt) -> Result<Stage, StatusCode> {
    let snapshot = match &policy.policy {
        AgentPolicy::Active(snapshot) => snapshot,
        AgentPolicy::Revoked => {
            return Ok(Stage::Denied(InspectionDenial::new(
                DenialCode::PolicyRevoked,
            )))
        }
        AgentPolicy::Closed => {
            return Ok(Stage::Denied(InspectionDenial::new(
                DenialCode::PolicyClosed,
            )))
        }
    };
    match inspect(wire, intent, snapshot, Some(&policy.binding)) {
        Verdict::Allow(transfer) => {
            let message = decode_transaction(wire)
                .map_err(|_| StatusCode::BAD_REQUEST)?
                .message;
            Expected::new(&message, transfer)
                .map(Stage::Simulate)
                .ok_or(StatusCode::INTERNAL_SERVER_ERROR)
        }
        Verdict::Deny(reason) => Ok(Stage::Denied(InspectionDenial::from_reason(reason))),
        Verdict::Undecodable(_) => Err(StatusCode::BAD_REQUEST),
    }
}

/// Never allows without a successful simulation: an unreachable RPC or a response it cannot read
/// is unavailable, like the policy read.
async fn simulate<S: Simulator>(
    simulator: &S,
    wire: &[u8],
    expected: &Expected,
) -> Result<Vec<InspectionDenial>, StatusCode> {
    let value = simulator
        .simulate(wire, expected.accounts())
        .await
        .map_err(|Unavailable| StatusCode::SERVICE_UNAVAILABLE)?;
    match simulation::check(&value, expected) {
        Ok(()) => Ok(Vec::new()),
        Err(Rejection::Deny(denial)) => Ok(vec![InspectionDenial::from_simulation(denial)]),
        Err(Rejection::MalformedResponse) => {
            eprintln!("transaction simulation response is malformed");
            Err(StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

pub(crate) struct EvaluatedInspection {
    pub(crate) inspection_id: String,
    pub(crate) verdict: InspectionVerdict,
    pub(crate) reasons: Vec<InspectionDenial>,
    pub(crate) as_of_slot: u64,
}

fn derive_inspection_id(
    organization_id: &str,
    agent_id: &str,
    as_of_slot: u64,
    wire: &[u8],
    intent: &PaymentIntent,
) -> String {
    use sha2::{Digest, Sha256};

    let mut hash = Sha256::new();
    hash.update(b"tsix-inspection-v1");
    hash.update((organization_id.len() as u64).to_be_bytes());
    hash.update(organization_id.as_bytes());
    hash.update((agent_id.len() as u64).to_be_bytes());
    hash.update(agent_id.as_bytes());
    hash.update(as_of_slot.to_be_bytes());
    hash.update((wire.len() as u64).to_be_bytes());
    hash.update(wire);
    hash.update(intent.payer.0);
    hash.update(intent.source_token_account.0);
    hash.update(intent.destination_token_account.0);
    hash.update(intent.mint.0);
    hash.update(intent.amount.to_be_bytes());
    hash.update([intent.decimals]);
    let digest = hash.finalize();
    let mut id = String::with_capacity(5 + 32);
    id.push_str("insp_");
    for byte in &digest[..16] {
        use std::fmt::Write;
        let _ = write!(&mut id, "{byte:02x}");
    }
    id
}

pub(crate) async fn evaluate<S: PolicyLookup + Simulator>(
    source: &S,
    organization_id: &str,
    agent_id: &str,
    wire: &[u8],
    intent: &PaymentIntent,
) -> Result<EvaluatedInspection, StatusCode> {
    let policy = source
        .policy(organization_id, agent_id)
        .await
        .map_err(|Unavailable| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let reasons = match verdict(wire, intent, &policy)? {
        Stage::Denied(denial) => vec![denial],
        Stage::Simulate(expected) => simulate(source, wire, &expected).await?,
    };
    let verdict = if reasons.is_empty() {
        InspectionVerdict::Allow
    } else {
        InspectionVerdict::Deny
    };
    Ok(EvaluatedInspection {
        inspection_id: derive_inspection_id(
            organization_id,
            agent_id,
            policy.as_of_slot,
            wire,
            intent,
        ),
        verdict,
        reasons,
        as_of_slot: policy.as_of_slot,
    })
}

/// Inspect a transaction before signing
///
/// Verifies the signed request and consumes its nonce. Decodes the transaction and checks it against the declared payment and the agent's policy, read from the policy mirror of its own organization. Allows only a single TransferChecked that matches the declared payment exactly, within a mint and per-payment limit of the policy, alongside optional compute budget instructions. The transfer is either a direct instruction authorized by the payer, or the only inner instruction of a Swig SignV2 for the agent's bound Swig account and role, signed by the bound role authority as fee payer, authorized by the Swig wallet address and debiting the wallet's associated token account for the mint. Any other program, Swig instruction or inner instruction is denied. A transaction that passes these checks is then simulated over Solana RPC at finalized commitment, without signature verification and with the bank's recent blockhash. A failing simulation denies. The source token account must lose exactly the amount and the destination token account must gain exactly the amount, measured from the pre- and post-simulation balances of the same simulation; any other change to either account denies, so a Token-2022 transfer fee that credits less than the amount denies. Read-only: nothing is signed or sent. On-chain state stays authoritative.
#[utoipa::path(
    post, path = "/v1/organizations/{organization_id}/agents/{agent_id}/inspections", operation_id = "inspectTransaction", tag = "inspection",
    params(
        ("organization_id" = String, Path), ("agent_id" = String, Path),
        ("X-TSIX-Timestamp" = String, Header), ("X-TSIX-Nonce" = String, Header),
        ("X-TSIX-Signature" = String, Header)
    ),
    request_body = InspectTransaction,
    responses(
        (status = 200, description = "Inspection verdict", body = TransactionInspection),
        (status = 400, description = "Malformed request or undecodable transaction"),
        (status = 401, description = "Invalid, expired or replayed authentication"),
        (status = 404, description = "No policy is configured for this agent"),
        (status = 503, description = "Registry, policy source or simulation RPC is unavailable")
    ),
)]
async fn inspect_transaction<S: PolicyLookup + Simulator>(
    State(state): State<InspectionState<S>>,
    OriginalUri(uri): OriginalUri,
    Path((organization_id, agent_id)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<TransactionInspection>, StatusCode> {
    authenticate(
        &state.db,
        &organization_id,
        &agent_id,
        &method,
        &uri,
        &headers,
        &body,
    )
    .await?;
    let (wire, intent) = parse_request(&body).ok_or(StatusCode::BAD_REQUEST)?;
    let evaluation =
        evaluate(&*state.source, &organization_id, &agent_id, &wire, &intent).await?;
    Ok(Json(TransactionInspection {
        organization_id,
        agent_id,
        verdict: evaluation.verdict,
        reasons: evaluation.reasons,
        as_of_slot: evaluation.as_of_slot.to_string(),
    }))
}

#[cfg(test)]
mod tests;
