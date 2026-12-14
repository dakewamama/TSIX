use std::{
    collections::{HashMap, HashSet},
    fmt,
    future::Future,
    sync::{Arc, Mutex},
};

use axum::{
    body::Bytes,
    extract::{OriginalUri, Path, State},
    http::{HeaderMap, Method, StatusCode},
    routing::get,
    Json, Router,
};
use serde::Serialize;
use sqlx_postgres::PgPool;
use utoipa::ToSchema;

use crate::{
    identity::valid_id,
    inspection::Address,
    policy_mirror::{
        read_policy, AccountSnapshot, PolicyMirror, PolicyRecord, PolicySource, PolicyState, Read,
        Refusal, RoleBinding, Slot, WatermarkSource,
    },
    request_auth::authenticate,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MintBudget {
    pub mint: [u8; 32],
    pub limit: u64,
    pub remaining: u64,
    /// Amount already settled in the current window, in base units of the mint.
    pub settled: u64,
    /// Exposure reserved by executions that have not settled or failed yet.
    pub unresolved: u64,
    pub window_slots: Option<u64>,
}

/// The deepest delegation chain the bindings may describe, counted as parent links. The design
/// caps delegation depth at 3.
pub const MAX_DELEGATION_DEPTH: usize = 3;

pub struct Budget {
    pub as_of_slot: u64,
    pub limits: Vec<MintBudget>,
}

#[derive(Debug)]
pub struct Unavailable;

/// Read model for agent budgets, keyed by organization and agent.
pub trait BudgetSource: Send + Sync + 'static {
    fn budget(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> impl Future<Output = Result<Option<Budget>, Unavailable>> + Send;
}

/// `None` is a service without a configured policy source; every read is unavailable.
impl<S: BudgetSource> BudgetSource for Option<S> {
    async fn budget(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> Result<Option<Budget>, Unavailable> {
        match self {
            Some(source) => source.budget(organization_id, agent_id).await,
            None => Err(Unavailable),
        }
    }
}

impl<S: BudgetSource> BudgetSource for Arc<S> {
    async fn budget(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> Result<Option<Budget>, Unavailable> {
        (**self).budget(organization_id, agent_id).await
    }
}

/// One agent's Swig account, the id of its role in that account and the role's authority key.
/// A delegated agent also names the agent it delegates from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub organization_id: String,
    pub agent_id: String,
    pub account: Address,
    pub role: RoleBinding,
    pub parent: Option<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingError {
    Empty,
    /// Entry `n` (from zero) is not `organization/agent=ACCOUNT#ROLE@AUTHORITY[>organization/agent]`.
    Malformed(usize),
    DuplicateAgent(usize),
    /// The mirror holds one policy per account, so two agents cannot share one.
    DuplicateAccount(usize),
    /// Entry `n` names a parent that is not bound.
    UnknownParent(usize),
    /// Entry `n` is part of a delegation cycle.
    DelegationCycle(usize),
    /// Entry `n` sits below more than [`MAX_DELEGATION_DEPTH`] parent links.
    DelegationTooDeep(usize),
}

impl fmt::Display for BindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("AGENT_CONTROL_SWIG_BINDINGS lists no agents"),
            Self::Malformed(n) => write!(
                f,
                "AGENT_CONTROL_SWIG_BINDINGS entry {n} is not organization/agent=ACCOUNT#ROLE@AUTHORITY[>organization/agent]"
            ),
            Self::DuplicateAgent(n) => {
                write!(f, "AGENT_CONTROL_SWIG_BINDINGS entry {n} repeats an agent")
            }
            Self::DuplicateAccount(n) => {
                write!(
                    f,
                    "AGENT_CONTROL_SWIG_BINDINGS entry {n} repeats a Swig account"
                )
            }
            Self::UnknownParent(n) => {
                write!(f, "AGENT_CONTROL_SWIG_BINDINGS entry {n} names an unbound parent")
            }
            Self::DelegationCycle(n) => {
                write!(f, "AGENT_CONTROL_SWIG_BINDINGS entry {n} closes a delegation cycle")
            }
            Self::DelegationTooDeep(n) => write!(
                f,
                "AGENT_CONTROL_SWIG_BINDINGS entry {n} is below more than {MAX_DELEGATION_DEPTH} parent links"
            ),
        }
    }
}

impl std::error::Error for BindingError {}

type AgentKey = (String, String);

fn parse_binding(entry: &str) -> Option<(Binding, Option<AgentKey>)> {
    let (agent, target) = entry.split_once('=')?;
    let (organization_id, agent_id) = agent.split_once('/')?;
    let (target, parent) = match target.split_once('>') {
        Some((target, parent)) => {
            let (parent_organization, parent_agent) = parent.split_once('/')?;
            if !valid_id(parent_organization) || !valid_id(parent_agent) {
                return None;
            }
            (
                target,
                Some((parent_organization.to_owned(), parent_agent.to_owned())),
            )
        }
        None => (target, None),
    };
    let (account, role) = target.split_once('#')?;
    let (role, authority) = role.split_once('@')?;
    if !valid_id(organization_id)
        || !valid_id(agent_id)
        || !role.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let account: [u8; 32] = bs58::decode(account).into_vec().ok()?.try_into().ok()?;
    let authority: [u8; 32] = bs58::decode(authority).into_vec().ok()?.try_into().ok()?;
    Some((
        Binding {
            organization_id: organization_id.into(),
            agent_id: agent_id.into(),
            account: Address(account),
            role: RoleBinding {
                role_id: role.parse().ok()?,
                authority: Address(authority),
            },
            parent: None,
        },
        parent,
    ))
}

/// Parses comma-separated `organization/agent=ACCOUNT#ROLE@AUTHORITY[>organization/agent]`
/// entries, with the account and the role's Ed25519 authority key in base58. An optional
/// `>organization/agent` suffix names the parent this agent delegates from. A role held by any
/// other key fails the read. Parents must be bound, form no cycle and leave at most
/// [`MAX_DELEGATION_DEPTH`] links to the root.
pub fn parse_bindings(text: &str) -> Result<Vec<Binding>, BindingError> {
    let mut entries = Vec::new();
    let mut agents = HashSet::new();
    let mut accounts = HashSet::new();
    for (n, entry) in text.split(',').map(str::trim).enumerate() {
        if entry.is_empty() {
            continue;
        }
        let (binding, parent) = parse_binding(entry).ok_or(BindingError::Malformed(n))?;
        let key = (binding.organization_id.clone(), binding.agent_id.clone());
        if !agents.insert(key.clone()) {
            return Err(BindingError::DuplicateAgent(n));
        }
        if !accounts.insert(binding.account) {
            return Err(BindingError::DuplicateAccount(n));
        }
        entries.push((key, binding, parent));
    }
    if entries.is_empty() {
        return Err(BindingError::Empty);
    }
    let index: HashMap<AgentKey, usize> = entries
        .iter()
        .enumerate()
        .map(|(n, (key, _, _))| (key.clone(), n))
        .collect();
    for (n, (_, _, parent)) in entries.iter().enumerate() {
        let mut current = parent.clone();
        let mut seen = HashSet::new();
        let mut depth = 0usize;
        while let Some(key) = current.clone() {
            if !seen.insert(key.clone()) {
                return Err(BindingError::DelegationCycle(n));
            }
            let Some(&parent_index) = index.get(&key) else {
                return Err(BindingError::UnknownParent(n));
            };
            depth += 1;
            if depth > MAX_DELEGATION_DEPTH {
                return Err(BindingError::DelegationTooDeep(n));
            }
            current = entries[parent_index].2.clone();
        }
    }
    Ok(entries
        .into_iter()
        .map(|(_, mut binding, parent)| {
            binding.parent = parent;
            binding
        })
        .collect())
}

/// Serves budgets from the slot-tagged policy mirror. Each read first observes the latest
/// finalized slot, so a cached snapshot is served only while it is within `max_lag` of it.
///
/// A binding may name a parent. The child's effective limit and remaining amount are capped by
/// every ancestor's window limit and uncommitted amount, so a delegated agent never outspends the
/// agent it delegates from. Swig roles are flat ([ADR 0015]); the cap is enforced here and by the
/// child's own on-chain role, not by charging the ancestor on chain.
pub struct MirrorBudget<S> {
    source: S,
    mirror: Mutex<PolicyMirror>,
    accounts: HashMap<AgentKey, (Address, RoleBinding)>,
    parents: HashMap<AgentKey, AgentKey>,
    /// The last finalized active limits of each account. Revocation keeps this so commitments
    /// recorded before it stay visible after the role is removed.
    last_known: Mutex<HashMap<Address, Vec<KnownMint>>>,
}

/// A mint's figures from the last finalized active snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
struct KnownMint {
    mint: [u8; 32],
    limit: u64,
    settled: u64,
    unresolved: u64,
    window_slots: Option<u64>,
}

impl KnownMint {
    fn from_record(record: &PolicyRecord) -> Option<Vec<Self>> {
        let mut seen = HashSet::new();
        record
            .mints
            .iter()
            .map(|entry| {
                if !seen.insert(entry.mint) || entry.committed > entry.available {
                    return None;
                }
                Some(Self {
                    mint: entry.mint.0,
                    limit: entry.per_payment_limit,
                    settled: entry.settled,
                    unresolved: entry.committed,
                    window_slots: entry.window_slots,
                })
            })
            .collect()
    }
}

impl<S> MirrorBudget<S> {
    pub fn new(source: S, bindings: &[Binding], max_lag: u64) -> Result<Self, BindingError> {
        let mirror =
            PolicyMirror::new(max_lag, Slot(1), bindings.len()).map_err(|_| BindingError::Empty)?;
        Ok(Self {
            source,
            mirror: Mutex::new(mirror),
            accounts: bindings
                .iter()
                .map(|b| {
                    (
                        (b.organization_id.clone(), b.agent_id.clone()),
                        (b.account, b.role),
                    )
                })
                .collect(),
            parents: bindings
                .iter()
                .filter_map(|b| {
                    b.parent.as_ref().map(|parent| {
                        (
                            (b.organization_id.clone(), b.agent_id.clone()),
                            parent.clone(),
                        )
                    })
                })
                .collect(),
            last_known: Mutex::new(HashMap::new()),
        })
    }

    /// The agent's bound Swig account and role, or `None` for an unbound agent.
    pub fn binding(&self, organization_id: &str, agent_id: &str) -> Option<(Address, RoleBinding)> {
        let key = (organization_id.to_owned(), agent_id.to_owned());
        self.accounts.get(&key).copied()
    }

    /// The policy source, which also serves transaction simulation.
    pub fn source(&self) -> &S {
        &self.source
    }

    /// The agent followed by its parents up to the root.
    fn ancestry(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> Option<Vec<(Address, RoleBinding)>> {
        let mut key = (organization_id.to_owned(), agent_id.to_owned());
        let mut chain = Vec::new();
        loop {
            chain.push(*self.accounts.get(&key)?);
            match self.parents.get(&key) {
                Some(parent) => key = parent.clone(),
                None => return Some(chain),
            }
        }
    }

    fn known(&self, account: Address) -> Result<Option<Vec<KnownMint>>, Unavailable> {
        Ok(self
            .last_known
            .lock()
            .map_err(|_| Unavailable)?
            .get(&account)
            .cloned())
    }
}

impl<S> MirrorBudget<S>
where
    S: PolicySource + WatermarkSource + Send + Sync + 'static,
{
    /// Reads the agent and every ancestor it delegates from, in that order, or `None` for an
    /// unbound agent. An active read updates the last finalized limits used after revocation.
    pub(crate) async fn read_chain(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> Result<Option<Vec<Read>>, Unavailable> {
        let Some(chain) = self.ancestry(organization_id, agent_id) else {
            return Ok(None);
        };
        let slot = self
            .source
            .finalized_slot()
            .await
            .map_err(|_| Unavailable)?;
        self.mirror.lock().map_err(|_| Unavailable)?.observe(slot);
        let mut reads = Vec::with_capacity(chain.len());
        for (account, _) in &chain {
            reads.push(read_policy(&self.mirror, &self.source, *account).await);
        }
        if let Read::Mirror { snapshot, .. } | Read::Rpc { snapshot, .. } = &reads[0] {
            if let PolicyState::Active(record) = &snapshot.state {
                if let Some(known) = KnownMint::from_record(record) {
                    self.last_known
                        .lock()
                        .map_err(|_| Unavailable)?
                        .insert(chain[0].0, known);
                }
            }
        }
        Ok(Some(reads))
    }
}

impl<S> BudgetSource for MirrorBudget<S>
where
    S: PolicySource + WatermarkSource + Send + Sync + 'static,
{
    async fn budget(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> Result<Option<Budget>, Unavailable> {
        let Some(reads) = self.read_chain(organization_id, agent_id).await? else {
            return Ok(None);
        };
        let account = self
            .binding(organization_id, agent_id)
            .ok_or(Unavailable)?
            .0;
        let known = self.known(account)?;
        budget_from_chain(&reads, known.as_deref()).map(Some)
    }
}

fn snapshot_of(read: &Read) -> Result<&AccountSnapshot, Unavailable> {
    match read {
        Read::Mirror { snapshot, .. } | Read::Rpc { snapshot, .. } => Ok(snapshot),
        Read::Unavailable { .. } => Err(Unavailable),
    }
}

/// A revoked role keeps its last finalized settled and unresolved amounts, but can spend nothing.
/// Ancestors cap both the limit and the remaining amount of every mint. A mint an ancestor does
/// not allow is capped to zero; an ancestor that is revoked, closed or unavailable denies the
/// child's mint.
fn budget_from_chain(reads: &[Read], known: Option<&[KnownMint]>) -> Result<Budget, Unavailable> {
    let snapshot = snapshot_of(&reads[0])?;
    let active = matches!(snapshot.state, PolicyState::Active(_));
    let mut limits: Vec<MintBudget> = if let PolicyState::Active(record) = &snapshot.state {
        reads[0].authorize().map_err(|_| Unavailable)?;
        record
            .mints
            .iter()
            .map(|entry| {
                Ok(MintBudget {
                    mint: entry.mint.0,
                    limit: entry.per_payment_limit,
                    remaining: entry
                        .available
                        .checked_sub(entry.committed)
                        .ok_or(Unavailable)?,
                    settled: entry.settled,
                    unresolved: entry.committed,
                    window_slots: entry.window_slots,
                })
            })
            .collect::<Result<_, Unavailable>>()?
    } else {
        known
            .unwrap_or_default()
            .iter()
            .map(|entry| MintBudget {
                mint: entry.mint,
                limit: entry.limit,
                remaining: 0,
                settled: entry.settled,
                unresolved: entry.unresolved,
                window_slots: entry.window_slots,
            })
            .collect()
    };
    let mut as_of_slot = snapshot.slot.0;
    if active {
        for ancestor in &reads[1..] {
            let snapshot = snapshot_of(ancestor)?;
            as_of_slot = as_of_slot.min(snapshot.slot.0);
            let record = match ancestor.authorize() {
                Ok(_) => match &snapshot.state {
                    PolicyState::Active(record) => record,
                    PolicyState::Revoked | PolicyState::Closed => unreachable!(),
                },
                Err(Refusal::Revoked | Refusal::Closed) => {
                    for limit in &mut limits {
                        limit.limit = 0;
                        limit.remaining = 0;
                    }
                    continue;
                }
                Err(_) => return Err(Unavailable),
            };
            for limit in &mut limits {
                match record.mints.iter().find(|entry| entry.mint.0 == limit.mint) {
                    Some(entry) => {
                        limit.limit = limit.limit.min(entry.per_payment_limit);
                        limit.remaining = limit.remaining.min(
                            entry
                                .available
                                .checked_sub(entry.committed)
                                .ok_or(Unavailable)?,
                        );
                    }
                    None => {
                        limit.limit = 0;
                        limit.remaining = 0;
                    }
                }
            }
        }
    }
    Ok(Budget { as_of_slot, limits })
}

#[derive(Serialize, ToSchema)]
pub struct BudgetLimit {
    /// Token mint the limit applies to.
    #[schema(pattern = "^[1-9A-HJ-NP-Za-km-z]{32,44}$")]
    mint: String,
    /// Limit for one window in integer base units of the mint, capped by every parent in the delegation chain.
    #[schema(pattern = "^(0|[1-9][0-9]{0,19})$")]
    limit: String,
    /// Amount left in the current window in integer base units of the mint. Zero when the role or an ancestor is revoked.
    #[schema(pattern = "^(0|[1-9][0-9]{0,19})$")]
    remaining: String,
    /// Amount already settled in the current window in integer base units of the mint. Stays visible after revocation.
    #[schema(pattern = "^(0|[1-9][0-9]{0,19})$")]
    settled: String,
    /// Amount reserved by executions that have not settled in integer base units of the mint. Stays visible after revocation.
    #[schema(pattern = "^(0|[1-9][0-9]{0,19})$")]
    unresolved: String,
    /// Window length in slots, or null for a limit that never resets.
    #[schema(pattern = "^[1-9][0-9]{0,19}$", required = true)]
    window_slots: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct AgentBudget {
    organization_id: String,
    agent_id: String,
    /// Slot at which these figures were observed. On-chain state stays authoritative.
    #[schema(pattern = "^(0|[1-9][0-9]{0,19})$")]
    as_of_slot: String,
    limits: Vec<BudgetLimit>,
}

impl AgentBudget {
    fn new(organization_id: String, agent_id: String, budget: Budget) -> Option<Self> {
        let limits = budget
            .limits
            .into_iter()
            .map(|entry| {
                (entry.remaining <= entry.limit && entry.window_slots != Some(0)).then(|| {
                    BudgetLimit {
                        mint: bs58::encode(entry.mint).into_string(),
                        limit: entry.limit.to_string(),
                        remaining: entry.remaining.to_string(),
                        settled: entry.settled.to_string(),
                        unresolved: entry.unresolved.to_string(),
                        window_slots: entry.window_slots.map(|slots| slots.to_string()),
                    }
                })
            })
            .collect::<Option<_>>()?;
        Some(Self {
            organization_id,
            agent_id,
            as_of_slot: budget.as_of_slot.to_string(),
            limits,
        })
    }
}

struct BudgetState<S> {
    db: PgPool,
    source: Arc<S>,
}

impl<S> Clone for BudgetState<S> {
    fn clone(&self) -> Self {
        Self {
            db: self.db.clone(),
            source: self.source.clone(),
        }
    }
}

pub fn routes<S: BudgetSource, T>(db: PgPool, source: S) -> Router<T> {
    Router::new()
        .route(
            "/v1/organizations/{organization_id}/agents/{agent_id}/budget",
            get(get_agent_budget::<S>),
        )
        .with_state(BudgetState {
            db,
            source: Arc::new(source),
        })
}

async fn read_budget<S: BudgetSource>(
    source: &S,
    organization_id: String,
    agent_id: String,
) -> Result<Json<AgentBudget>, StatusCode> {
    let budget = source
        .budget(&organization_id, &agent_id)
        .await
        .map_err(|Unavailable| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::NOT_FOUND)?;
    AgentBudget::new(organization_id, agent_id, budget)
        .map(Json)
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)
}

/// Read the authenticated agent budget
///
/// Verifies the signed request and consumes its nonce. Returns the agent's spending limits per mint in integer base units, read from the policy mirror of its own organization. On-chain state stays authoritative.
#[utoipa::path(
    get, path = "/v1/organizations/{organization_id}/agents/{agent_id}/budget", operation_id = "getAgentBudget", tag = "budget",
    params(
        ("organization_id" = String, Path), ("agent_id" = String, Path),
        ("X-TSIX-Timestamp" = String, Header), ("X-TSIX-Nonce" = String, Header),
        ("X-TSIX-Signature" = String, Header)
    ),
    responses(
        (status = 200, description = "Agent budget", body = AgentBudget),
        (status = 401, description = "Invalid, expired or replayed authentication"),
        (status = 404, description = "No budget is configured for this agent"),
        (status = 503, description = "Registry or budget source is unavailable")
    ),
)]
async fn get_agent_budget<S: BudgetSource>(
    State(state): State<BudgetState<S>>,
    OriginalUri(uri): OriginalUri,
    Path((organization_id, agent_id)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<AgentBudget>, StatusCode> {
    // The GET route also answers HEAD.
    if method != Method::GET {
        return Err(StatusCode::UNAUTHORIZED);
    }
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
    read_budget(&*state.source, organization_id, agent_id).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fixed {
        calls: AtomicUsize,
        result: fn(&str, &str) -> Result<Option<Budget>, Unavailable>,
    }

    impl BudgetSource for Fixed {
        async fn budget(&self, org: &str, agent: &str) -> Result<Option<Budget>, Unavailable> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            (self.result)(org, agent)
        }
    }

    fn fixed(result: fn(&str, &str) -> Result<Option<Budget>, Unavailable>) -> Fixed {
        Fixed {
            calls: AtomicUsize::new(0),
            result,
        }
    }

    fn acme_worker(org: &str, agent: &str) -> Result<Option<Budget>, Unavailable> {
        Ok((org == "acme" && agent == "worker").then(|| Budget {
            as_of_slot: 412_000_017,
            limits: vec![
                MintBudget {
                    mint: [7; 32],
                    limit: 5_000_000,
                    remaining: 1_250_000,
                    settled: 3_750_000,
                    unresolved: 250_000,
                    window_slots: Some(216_000),
                },
                MintBudget {
                    mint: [9; 32],
                    limit: u64::MAX,
                    remaining: u64::MAX,
                    settled: 0,
                    unresolved: 0,
                    window_slots: None,
                },
            ],
        }))
    }

    async fn read<S: BudgetSource>(
        source: &S,
        org: &str,
        agent: &str,
    ) -> Result<String, StatusCode> {
        read_budget(source, org.into(), agent.into())
            .await
            .map(|Json(budget)| serde_json::to_string(&budget).unwrap())
    }

    mod mirror {
        use super::*;
        use crate::policy_mirror::{
            rpc::tests::{
                account_value, active_agent, chain, stub, Stub, ACCOUNT, CONTEXT_SLOT,
                FINALIZED_SLOT,
            },
            swig_account::tests::{
                agent_account, role_account, swig_account, AGENT, DEVNET_USDC, RECURRING_CURRENT,
                RECURRING_LAST_RESET, WRAPPED_SOL,
            },
            RpcPolicySource,
        };
        use crate::swig::{Actions, Pubkey, SWIG_PROGRAM_ID};
        use serde_json::{json, Value};
        use std::sync::atomic::AtomicBool;

        const BINDINGS: &str = concat!(
            "acme/worker=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#1@29d2S7vB453rNYFdR5Ycwt7y9haRT5fwVwL9zTmBhfV2, ",
            "acme/other=11111111111111111111111111111111#4@3JF3sEqM796hk5WFqA6EtmEwJQ9quALszsfJyvXNQKy3"
        );

        const CHILD: &str = "75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d";
        const PARENT: &str = "8EKdKDq6GunEvgmJfxuK8fad7zWY4oTjnfKDEfo6weWe";
        const DELEGATION: &str = concat!(
            "acme/child=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#1@29d2S7vB453rNYFdR5Ycwt7y9haRT5fwVwL9zTmBhfV2>acme/parent, ",
            "acme/parent=8EKdKDq6GunEvgmJfxuK8fad7zWY4oTjnfKDEfo6weWe#1@4Ss5JMkXAD9Z7cktFEdrqeMuT6jGMF1pVozTyPHZ6zT4"
        );

        fn mirror_budget_for(stub: &Stub, text: &str) -> MirrorBudget<RpcPolicySource> {
            let bindings = parse_bindings(text).unwrap();
            let roles = bindings.iter().map(|b| (b.account, b.role)).collect();
            let source = RpcPolicySource::new(stub.url.clone(), roles).unwrap();
            MirrorBudget::new(source, &bindings, 150).unwrap()
        }

        fn mirror_budget(stub: &Stub) -> MirrorBudget<RpcPolicySource> {
            mirror_budget_for(stub, BINDINGS)
        }

        fn partly_spent_account() -> Vec<u8> {
            let mut data = agent_account();
            data[RECURRING_CURRENT..RECURRING_CURRENT + 8]
                .copy_from_slice(&250_000_000u64.to_le_bytes());
            data[RECURRING_LAST_RESET..RECURRING_LAST_RESET + 8]
                .copy_from_slice(&411_984_000u64.to_le_bytes());
            data
        }

        fn partly_spent(body: &Value) -> (u16, Value) {
            chain(
                body,
                account_value(&SWIG_PROGRAM_ID.to_base58(), &partly_spent_account()),
            )
        }

        fn parent_account() -> Vec<u8> {
            role_account(
                [0x33; 32],
                Actions::new()
                    .token_limit(Pubkey::from_base58(DEVNET_USDC).unwrap(), 3_000_000)
                    .token_limit(Pubkey::from_base58(WRAPPED_SOL).unwrap(), 1_000_000_000),
            )
        }

        fn revoked_account() -> Vec<u8> {
            swig_account(2, &[(1, &[0x22; 32], 0, Actions::new().all())])
        }

        fn parent_and_child(body: &Value) -> (u16, Value) {
            let data = if body["method"] == "getAccountInfo" {
                match body["params"][0].as_str() {
                    Some(CHILD) => partly_spent_account(),
                    Some(PARENT) => parent_account(),
                    _ => return (400, Value::Null),
                }
            } else {
                return chain(body, Value::Null);
            };
            chain(body, account_value(&SWIG_PROGRAM_ID.to_base58(), &data))
        }

        static REVOKED: AtomicBool = AtomicBool::new(false);

        fn revoking(body: &Value) -> (u16, Value) {
            let revoked = REVOKED.load(Ordering::SeqCst);
            if body["method"] == "getSlot" {
                let slot = if revoked {
                    CONTEXT_SLOT + 1_000
                } else {
                    FINALIZED_SLOT
                };
                return (200, json!({"jsonrpc": "2.0", "id": 1, "result": slot}));
            }
            if body["method"] != "getAccountInfo" {
                return chain(body, Value::Null);
            }
            let data = match body["params"][0].as_str() {
                Some(CHILD) if revoked => revoked_account(),
                Some(CHILD) => partly_spent_account(),
                Some(PARENT) => parent_account(),
                _ => return (400, Value::Null),
            };
            let (status, mut reply) =
                chain(body, account_value(&SWIG_PROGRAM_ID.to_base58(), &data));
            if revoked {
                reply["result"]["context"]["slot"] = (CONTEXT_SLOT + 1_000).into();
            }
            (status, reply)
        }

        #[test]
        fn bindings_parse_and_refuse_ambiguous_entries() {
            assert_eq!(
                parse_bindings(BINDINGS).unwrap()[0],
                Binding {
                    organization_id: "acme".into(),
                    agent_id: "worker".into(),
                    account: ACCOUNT,
                    role: AGENT,
                    parent: None,
                }
            );
            assert_eq!(parse_bindings(" , "), Err(BindingError::Empty));
            for (text, error) in [
                ("acme/worker=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d", BindingError::Malformed(0)),
                ("acme/worker=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#1", BindingError::Malformed(0)),
                ("acme/worker=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#1@", BindingError::Malformed(0)),
                ("acme/worker=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#1@abc", BindingError::Malformed(0)),
                ("ACME/worker=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#1@29d2S7vB453rNYFdR5Ycwt7y9haRT5fwVwL9zTmBhfV2", BindingError::Malformed(0)),
                ("acme/worker=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#+1@29d2S7vB453rNYFdR5Ycwt7y9haRT5fwVwL9zTmBhfV2", BindingError::Malformed(0)),
                ("acme/worker=abc#1@29d2S7vB453rNYFdR5Ycwt7y9haRT5fwVwL9zTmBhfV2", BindingError::Malformed(0)),
                (
                    "acme/worker=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#1@29d2S7vB453rNYFdR5Ycwt7y9haRT5fwVwL9zTmBhfV2,acme/worker=11111111111111111111111111111111#1@29d2S7vB453rNYFdR5Ycwt7y9haRT5fwVwL9zTmBhfV2",
                    BindingError::DuplicateAgent(1),
                ),
                (
                    "acme/worker=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#1@29d2S7vB453rNYFdR5Ycwt7y9haRT5fwVwL9zTmBhfV2,acme/other=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#2@3JF3sEqM796hk5WFqA6EtmEwJQ9quALszsfJyvXNQKy3",
                    BindingError::DuplicateAccount(1),
                ),
            ] {
                assert_eq!(parse_bindings(text), Err(error), "{text}");
            }
        }

        fn entry(
            organization: &str,
            agent: &str,
            account: [u8; 32],
            authority: [u8; 32],
            parent: Option<&str>,
        ) -> String {
            let mut text = format!(
                "{organization}/{agent}={}#1@{}",
                bs58::encode(account).into_string(),
                bs58::encode(authority).into_string()
            );
            if let Some(parent) = parent {
                text.push('>');
                text.push_str(parent);
            }
            text
        }

        #[test]
        fn ac09_bindings_accept_a_parent_chain_and_refuse_broken_ones() {
            let root = entry("acme", "root", [0x41; 32], [0x11; 32], None);
            let a = entry("acme", "a", [0x42; 32], [0x12; 32], Some("acme/root"));
            let b = entry("acme", "b", [0x43; 32], [0x13; 32], Some("acme/a"));
            let c = entry("acme", "c", [0x44; 32], [0x14; 32], Some("acme/b"));
            let parsed =
                parse_bindings(&[root.clone(), a.clone(), b.clone(), c.clone()].join(",")).unwrap();
            assert_eq!(parsed[3].parent, Some(("acme".into(), "b".into())));

            let d = entry("acme", "d", [0x45; 32], [0x15; 32], Some("acme/c"));
            assert_eq!(
                parse_bindings(&[root.clone(), a.clone(), b.clone(), c, d].join(",")),
                Err(BindingError::DelegationTooDeep(4))
            );
            assert_eq!(
                parse_bindings(&entry(
                    "acme",
                    "orphan",
                    [0x46; 32],
                    [0x16; 32],
                    Some("acme/missing")
                )),
                Err(BindingError::UnknownParent(0))
            );
            assert_eq!(
                parse_bindings(&entry(
                    "acme",
                    "self",
                    [0x47; 32],
                    [0x17; 32],
                    Some("acme/self")
                )),
                Err(BindingError::DelegationCycle(0))
            );
            let looped_root = entry("acme", "root", [0x41; 32], [0x11; 32], Some("acme/b"));
            assert_eq!(
                parse_bindings(&[looped_root, a, b].join(",")),
                Err(BindingError::DelegationCycle(0))
            );
        }

        #[tokio::test]
        async fn budget_reads_real_swig_limits_through_the_mirror() {
            let stub = stub(partly_spent).await;
            let source = mirror_budget(&stub);
            let expected = concat!(
                r#"{"organization_id":"acme","agent_id":"worker","as_of_slot":"412000017","limits":["#,
                r#"{"mint":"4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU","limit":"5000000","remaining":"5000000","settled":"0","unresolved":"0","window_slots":null},"#,
                r#"{"mint":"So11111111111111111111111111111111111111112","limit":"1000000000","remaining":"250000000","settled":"750000000","unresolved":"0","window_slots":"216000"}"#,
                r#"]}"#
            );
            assert_eq!(read(&source, "acme", "worker").await.unwrap(), expected);
            assert_eq!(stub.requests.lock().unwrap().len(), 2);
            assert_eq!(read(&source, "acme", "worker").await.unwrap(), expected);
            let methods: Vec<_> = stub
                .requests
                .lock()
                .unwrap()
                .iter()
                .map(|request| request["method"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(methods, ["getSlot", "getAccountInfo", "getSlot"]);
        }

        #[tokio::test]
        async fn ac09_a_delegated_agent_reads_limits_capped_by_its_parent() {
            let stub = stub(parent_and_child).await;
            let source = mirror_budget_for(&stub, DELEGATION);
            let expected = concat!(
                r#"{"organization_id":"acme","agent_id":"child","as_of_slot":"412000017","limits":["#,
                r#"{"mint":"4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU","limit":"3000000","remaining":"3000000","settled":"0","unresolved":"0","window_slots":null},"#,
                r#"{"mint":"So11111111111111111111111111111111111111112","limit":"1000000000","remaining":"250000000","settled":"750000000","unresolved":"0","window_slots":"216000"}"#,
                r#"]}"#
            );
            assert_eq!(read(&source, "acme", "child").await.unwrap(), expected);
            let methods: Vec<_> = stub
                .requests
                .lock()
                .unwrap()
                .iter()
                .map(|request| request["method"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(methods, ["getSlot", "getAccountInfo", "getAccountInfo"]);
        }

        #[tokio::test]
        async fn ac09_revocation_keeps_the_last_commitments_visible() {
            REVOKED.store(false, Ordering::SeqCst);
            let stub = stub(revoking).await;
            let source = mirror_budget_for(&stub, DELEGATION);
            let active = read(&source, "acme", "child").await.unwrap();
            assert!(active.contains(r#""remaining":"250000000""#), "{active}");
            assert!(active.contains(r#""settled":"750000000""#), "{active}");
            REVOKED.store(true, Ordering::SeqCst);
            let revoked = read(&source, "acme", "child").await.unwrap();
            assert!(revoked.contains(r#""remaining":"0""#), "{revoked}");
            assert!(revoked.contains(r#""settled":"750000000""#), "{revoked}");
        }

        #[tokio::test]
        async fn unbound_agents_are_not_found_without_an_rpc_read() {
            let stub = stub(active_agent).await;
            assert_eq!(
                read(&mirror_budget(&stub), "acme", "nobody").await,
                Err(StatusCode::NOT_FOUND)
            );
            assert!(stub.requests.lock().unwrap().is_empty());
        }

        #[tokio::test]
        async fn a_revoked_role_or_closed_account_has_no_limits() {
            let revoked = stub(|body| {
                let data = swig_account(2, &[(1, &[0x22; 32], 0, Actions::new().all())]);
                chain(body, account_value(&SWIG_PROGRAM_ID.to_base58(), &data))
            })
            .await;
            let closed = stub(|body| chain(body, Value::Null)).await;
            for stub in [revoked, closed] {
                assert_eq!(
                    read(&mirror_budget(&stub), "acme", "worker").await.unwrap(),
                    r#"{"organization_id":"acme","agent_id":"worker","as_of_slot":"412000017","limits":[]}"#
                );
            }
        }

        #[tokio::test]
        async fn an_unavailable_mirror_still_answers_service_unavailable() {
            let down = stub(|_| (503, Value::Null)).await;
            let undecodable = stub(|body| {
                chain(
                    body,
                    account_value(&SWIG_PROGRAM_ID.to_base58(), &agent_account()[..40]),
                )
            })
            .await;
            let behind = stub(|body| {
                let (status, mut reply) = active_agent(body);
                if body["method"] == "getAccountInfo" {
                    reply["result"]["context"]["slot"] = 411_999_999.into();
                }
                (status, reply)
            })
            .await;
            for stub in [down, undecodable, behind] {
                assert_eq!(
                    read(&mirror_budget(&stub), "acme", "worker").await,
                    Err(StatusCode::SERVICE_UNAVAILABLE)
                );
            }
            assert_eq!(
                read(&None::<Fixed>, "acme", "worker").await,
                Err(StatusCode::SERVICE_UNAVAILABLE)
            );
        }
    }

    #[tokio::test]
    async fn budget_serializes_amounts_as_decimal_strings_with_their_mint() {
        let source = fixed(acme_worker);
        assert_eq!(
            read(&source, "acme", "worker").await.unwrap(),
            concat!(
                r#"{"organization_id":"acme","agent_id":"worker","as_of_slot":"412000017","limits":["#,
                r#"{"mint":"US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx","limit":"5000000","remaining":"1250000","settled":"3750000","unresolved":"250000","window_slots":"216000"},"#,
                r#"{"mint":"cGfHiC6Kgg3FpFZvgwGcswsCRtp4aBP2fzuXRQPizuN","limit":"18446744073709551615","remaining":"18446744073709551615","settled":"0","unresolved":"0","window_slots":null}"#,
                r#"]}"#
            )
        );
    }

    #[tokio::test]
    async fn budget_reads_are_keyed_by_organization_and_agent() {
        let source = fixed(acme_worker);
        assert_eq!(
            read(&source, "other", "worker").await,
            Err(StatusCode::NOT_FOUND)
        );
        assert_eq!(
            read(&source, "acme", "other").await,
            Err(StatusCode::NOT_FOUND)
        );
    }

    #[tokio::test]
    async fn unavailable_or_inconsistent_sources_return_service_unavailable() {
        assert_eq!(
            read(&fixed(|_, _| Err(Unavailable)), "acme", "worker").await,
            Err(StatusCode::SERVICE_UNAVAILABLE)
        );
        let overspent = fixed(|_, _| {
            Ok(Some(Budget {
                as_of_slot: 1,
                limits: vec![MintBudget {
                    mint: [7; 32],
                    limit: 10,
                    remaining: 11,
                    settled: 0,
                    unresolved: 0,
                    window_slots: None,
                }],
            }))
        });
        assert_eq!(
            read(&overspent, "acme", "worker").await,
            Err(StatusCode::SERVICE_UNAVAILABLE)
        );
        let empty_window = fixed(|_, _| {
            Ok(Some(Budget {
                as_of_slot: 1,
                limits: vec![MintBudget {
                    mint: [7; 32],
                    limit: 10,
                    remaining: 1,
                    settled: 0,
                    unresolved: 0,
                    window_slots: Some(0),
                }],
            }))
        });
        assert_eq!(
            read(&empty_window, "acme", "worker").await,
            Err(StatusCode::SERVICE_UNAVAILABLE)
        );
        assert!(None::<Fixed>.budget("acme", "worker").await.is_err());
    }

    mod delegation {
        use super::*;
        use crate::policy_mirror::{Commitment, MintBudget as MirrorMint};

        fn mint_budget(
            mint: [u8; 32],
            per_payment_limit: u64,
            available: u64,
            settled: u64,
            window_slots: Option<u64>,
        ) -> MirrorMint {
            MirrorMint {
                mint: Address(mint),
                per_payment_limit,
                available,
                committed: 0,
                settled,
                window_slots,
            }
        }

        fn active(account: u8, slot: u64, mints: Vec<MirrorMint>) -> Read {
            Read::Rpc {
                snapshot: AccountSnapshot {
                    account: Address([account; 32]),
                    slot: Slot(slot),
                    commitment: Commitment::Finalized,
                    state: PolicyState::Active(PolicyRecord {
                        mints,
                        max_priority_fee_lamports: 0,
                    }),
                },
                watermark: Slot(slot),
                divergent: false,
            }
        }

        fn revoked(account: u8, slot: u64) -> Read {
            Read::Rpc {
                snapshot: AccountSnapshot {
                    account: Address([account; 32]),
                    slot: Slot(slot),
                    commitment: Commitment::Finalized,
                    state: PolicyState::Revoked,
                },
                watermark: Slot(slot),
                divergent: false,
            }
        }

        #[test]
        fn ac09_a_child_is_capped_by_every_ancestor() {
            let mint = [7; 32];
            let child = active(
                0x5a,
                20,
                vec![mint_budget(mint, 5_000_000, 5_000_000, 0, Some(100))],
            );
            let parent = active(
                0x6b,
                19,
                vec![mint_budget(mint, 3_000_000, 2_500_000, 500_000, Some(100))],
            );
            let root = active(
                0x7c,
                18,
                vec![mint_budget(
                    mint,
                    4_000_000,
                    1_000_000,
                    3_000_000,
                    Some(100),
                )],
            );
            let budget = budget_from_chain(&[child, parent, root], None).unwrap();
            assert_eq!(budget.as_of_slot, 18);
            assert_eq!(
                budget.limits,
                vec![MintBudget {
                    mint,
                    limit: 3_000_000,
                    remaining: 1_000_000,
                    settled: 0,
                    unresolved: 0,
                    window_slots: Some(100),
                }]
            );
        }

        #[test]
        fn ac09_a_mint_missing_from_an_ancestor_is_capped_to_zero() {
            let mint = [7; 32];
            let other = [8; 32];
            let child = active(
                0x5a,
                20,
                vec![mint_budget(
                    mint,
                    5_000_000,
                    5_000_000,
                    1_000_000,
                    Some(100),
                )],
            );
            let parent = active(
                0x6b,
                19,
                vec![mint_budget(other, 9_000_000, 9_000_000, 0, None)],
            );
            let budget = budget_from_chain(&[child, parent], None).unwrap();
            assert_eq!(
                budget.limits,
                vec![MintBudget {
                    mint,
                    limit: 0,
                    remaining: 0,
                    settled: 1_000_000,
                    unresolved: 0,
                    window_slots: Some(100),
                }]
            );
        }

        #[test]
        fn ac09_revocation_keeps_settled_and_unresolved_visible() {
            let mint = [7; 32];
            let known = vec![KnownMint {
                mint,
                limit: 5_000_000,
                settled: 1_500_000,
                unresolved: 400_000,
                window_slots: Some(100),
            }];
            let budget = budget_from_chain(&[revoked(0x5a, 21)], Some(&known)).unwrap();
            assert_eq!(
                budget.limits,
                vec![MintBudget {
                    mint,
                    limit: 5_000_000,
                    remaining: 0,
                    settled: 1_500_000,
                    unresolved: 400_000,
                    window_slots: Some(100),
                }]
            );
        }

        #[test]
        fn ac09_a_revoked_ancestor_zeroes_the_child_but_keeps_its_commitments() {
            let mint = [7; 32];
            let child = active(
                0x5a,
                20,
                vec![mint_budget(
                    mint,
                    5_000_000,
                    4_000_000,
                    1_000_000,
                    Some(100),
                )],
            );
            let budget = budget_from_chain(&[child, revoked(0x6b, 19)], None).unwrap();
            assert_eq!(
                budget.limits,
                vec![MintBudget {
                    mint,
                    limit: 0,
                    remaining: 0,
                    settled: 1_000_000,
                    unresolved: 0,
                    window_slots: Some(100),
                }]
            );
        }
    }

    #[tokio::test]
    async fn unauthenticated_requests_never_reach_the_budget_source() {
        use sqlx_postgres::PgPoolOptions;
        use std::io::{Read, Write};
        use tokio::net::TcpListener;

        let db = PgPoolOptions::new()
            .connect_lazy("postgres://127.0.0.1/agents")
            .unwrap();
        let source = Arc::new(fixed(acme_worker));
        let state = BudgetState {
            db,
            source: source.clone(),
        };
        let app = Router::new()
            .route(
                "/v1/organizations/{organization_id}/agents/{agent_id}/budget",
                get(get_agent_budget::<Fixed>),
            )
            .with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
        for (path, headers) in [
            ("/v1/organizations/acme/agents/worker/budget", ""),
            ("/v1/organizations/ACME/agents/worker/budget", ""),
            (
                "/v1/organizations/acme/agents/worker/budget",
                "X-TSIX-Timestamp: 0\r\nX-TSIX-Nonce: local_request_01\r\nX-TSIX-Signature: 1\r\n",
            ),
        ] {
            let request = format!(
                "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{headers}\r\n"
            );
            let response = tokio::task::spawn_blocking(move || {
                let mut stream = std::net::TcpStream::connect(addr).unwrap();
                stream.write_all(request.as_bytes()).unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).unwrap();
                response
            })
            .await
            .unwrap();
            assert!(response.starts_with("HTTP/1.1 401 "), "{path}: {response}");
        }
        server.abort();
        assert_eq!(source.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    #[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
    async fn signed_budget_reads_stay_inside_the_agent_organization() {
        use ed25519_dalek::{Signer, SigningKey};
        use sha2::{Digest, Sha256};
        use sqlx_core::{migrate::Migrator, query::query};
        use sqlx_postgres::PgPoolOptions;
        use std::{
            io::{Read, Write},
            time::{SystemTime, UNIX_EPOCH},
        };
        use tokio::net::TcpListener;

        let url = std::env::var("AGENT_CONTROL_TEST_DATABASE_URL").unwrap();
        let db = PgPoolOptions::new().connect(&url).await.unwrap();
        Migrator::new(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/migrations"
        )))
        .await
        .unwrap()
        .run(&db)
        .await
        .unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let own = format!("budget-{}", now.as_nanos());
        let other = format!("{own}-other");
        let own_key = SigningKey::from_bytes(&[31; 32]);
        let other_key = SigningKey::from_bytes(&[32; 32]);
        for (org, key, wallet) in [(&own, &own_key, [41u8; 32]), (&other, &other_key, [42; 32])] {
            query("INSERT INTO agent_control.organizations (id) VALUES ($1)")
                .bind(org)
                .execute(&db)
                .await
                .unwrap();
            query("INSERT INTO agent_control.agents (organization_id, id, wallet, request_key) VALUES ($1, 'worker', $2, $3)")
                .bind(org)
                .bind(wallet.as_slice())
                .bind(key.verifying_key().to_bytes().as_slice())
                .execute(&db)
                .await
                .unwrap();
        }
        fn own_only(org: &str, agent: &str) -> Result<Option<Budget>, Unavailable> {
            Ok(
                (org.starts_with("budget-") && !org.ends_with("-other") && agent == "worker").then(
                    || Budget {
                        as_of_slot: 77,
                        limits: vec![MintBudget {
                            mint: [7; 32],
                            limit: 900,
                            remaining: 400,
                            settled: 500,
                            unresolved: 0,
                            window_slots: Some(9000),
                        }],
                    },
                ),
            )
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app: Router = routes(db.clone(), fixed(own_only));
        let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
        let get = |org: &str, key: &SigningKey, nonce: &str| {
            let path = format!("/v1/organizations/{org}/agents/worker/budget");
            let seconds = now.as_secs();
            let hash = Sha256::digest([]);
            let canonical =
                format!("tsix-agent-request-v1\nGET\n{path}\n{hash:x}\n{seconds}\n{nonce}");
            let signature = bs58::encode(key.sign(canonical.as_bytes()).to_bytes()).into_string();
            let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nX-TSIX-Timestamp: {seconds}\r\nX-TSIX-Nonce: {nonce}\r\nX-TSIX-Signature: {signature}\r\n\r\n");
            tokio::task::spawn_blocking(move || {
                let mut stream = std::net::TcpStream::connect(addr).unwrap();
                stream.write_all(request.as_bytes()).unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).unwrap();
                response
            })
        };
        let response = get(&own, &own_key, "budget_read_own_01").await.unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200 "), "{response}");
        assert_eq!(
            body,
            format!(
                r#"{{"organization_id":"{own}","agent_id":"worker","as_of_slot":"77","limits":[{{"mint":"US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx","limit":"900","remaining":"400","settled":"500","unresolved":"0","window_slots":"9000"}}]}}"#
            )
        );
        let replay = get(&own, &own_key, "budget_read_own_01").await.unwrap();
        assert!(replay.starts_with("HTTP/1.1 401 "), "{replay}");
        let cross = get(&other, &own_key, "budget_read_cross1").await.unwrap();
        assert!(cross.starts_with("HTTP/1.1 401 "), "{cross}");
        let unbudgeted = get(&other, &other_key, "budget_read_other1").await.unwrap();
        assert!(unbudgeted.starts_with("HTTP/1.1 404 "), "{unbudgeted}");
        server.abort();
    }
}
