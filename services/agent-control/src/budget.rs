use std::{future::Future, sync::Arc};

use axum::{
    body::Bytes,
    extract::{OriginalUri, Path, State},
    http::{HeaderMap, Method, StatusCode},
    routing::get,
    Json, Router,
};
use ed25519_dalek::VerifyingKey;
use serde::Serialize;
use sqlx_core::query_as::query_as;
use sqlx_postgres::PgPool;
use utoipa::ToSchema;

use crate::{identity::valid_id, request_auth::Proof};

pub struct MintBudget {
    pub mint: [u8; 32],
    pub limit: u64,
    pub remaining: u64,
    pub window_slots: Option<u64>,
}

pub struct Budget {
    pub as_of_slot: u64,
    pub limits: Vec<MintBudget>,
}

pub struct Unavailable;

/// Read model for agent budgets, keyed by organization and agent.
pub trait BudgetSource: Send + Sync + 'static {
    fn budget(
        &self,
        organization_id: &str,
        agent_id: &str,
    ) -> impl Future<Output = Result<Option<Budget>, Unavailable>> + Send;
}

/// Serves no budgets until the policy mirror (AC-04) provides them.
pub struct Unconfigured;

impl BudgetSource for Unconfigured {
    async fn budget(&self, _: &str, _: &str) -> Result<Option<Budget>, Unavailable> {
        Err(Unavailable)
    }
}

#[derive(Serialize, ToSchema)]
pub struct BudgetLimit {
    /// Token mint the limit applies to.
    #[schema(pattern = "^[1-9A-HJ-NP-Za-km-z]{32,44}$")]
    mint: String,
    /// Limit for one window in integer base units of the mint.
    #[schema(pattern = "^(0|[1-9][0-9]{0,19})$")]
    limit: String,
    /// Amount left in the current window in integer base units of the mint.
    #[schema(pattern = "^(0|[1-9][0-9]{0,19})$")]
    remaining: String,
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

async fn authenticate(
    db: &PgPool,
    organization_id: &str,
    agent_id: &str,
    method: &Method,
    uri: &axum::http::Uri,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<(), StatusCode> {
    if !valid_id(organization_id) || !valid_id(agent_id) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let proof = Proof::from_headers(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let (request_key,): (Vec<u8>,) = query_as(
        "SELECT request_key FROM agent_control.agents WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(agent_id)
    .fetch_optional(db)
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    .ok_or(StatusCode::UNAUTHORIZED)?;
    let bytes = request_key
        .try_into()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let key = VerifyingKey::from_bytes(&bytes).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if method != Method::GET || !proof.verify(&key, method, uri, body) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    proof.reserve(db, organization_id, agent_id).await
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
                    window_slots: Some(216_000),
                },
                MintBudget {
                    mint: [9; 32],
                    limit: u64::MAX,
                    remaining: u64::MAX,
                    window_slots: None,
                },
            ],
        }))
    }

    async fn read(source: &Fixed, org: &str, agent: &str) -> Result<String, StatusCode> {
        read_budget(source, org.into(), agent.into())
            .await
            .map(|Json(budget)| serde_json::to_string(&budget).unwrap())
    }

    #[tokio::test]
    async fn budget_serializes_amounts_as_decimal_strings_with_their_mint() {
        let source = fixed(acme_worker);
        assert_eq!(
            read(&source, "acme", "worker").await.unwrap(),
            concat!(
                r#"{"organization_id":"acme","agent_id":"worker","as_of_slot":"412000017","limits":["#,
                r#"{"mint":"US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx","limit":"5000000","remaining":"1250000","window_slots":"216000"},"#,
                r#"{"mint":"cGfHiC6Kgg3FpFZvgwGcswsCRtp4aBP2fzuXRQPizuN","limit":"18446744073709551615","remaining":"18446744073709551615","window_slots":null}"#,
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
                    window_slots: Some(0),
                }],
            }))
        });
        assert_eq!(
            read(&empty_window, "acme", "worker").await,
            Err(StatusCode::SERVICE_UNAVAILABLE)
        );
        assert!(Unconfigured.budget("acme", "worker").await.is_err());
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
        for (org, key, wallet) in [(&own, &own_key, [41; 32]), (&other, &other_key, [42; 32])] {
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
                r#"{{"organization_id":"{own}","agent_id":"worker","as_of_slot":"77","limits":[{{"mint":"US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx","limit":"900","remaining":"400","window_slots":"9000"}}]}}"#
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
