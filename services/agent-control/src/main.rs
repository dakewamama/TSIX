mod approvals;
mod audit;
mod budget;
mod chain_events;
mod execution;
mod identity;
mod inspection;
mod inspections;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "indexer deliveries feed the policy mirror with AC-04"
    )
)]
mod policy_mirror;
mod request_auth;
mod simulation;
#[allow(unused_imports)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "endpoints adopt the Swig adapter with AC-08 and AC-09"
    )
)]
mod swig;

use std::{env, io, path::Path, sync::Arc};

use axum::{
    http::{header, HeaderValue, StatusCode},
    routing::get,
    Json, Router,
};
use serde::Serialize;
use sqlx_core::migrate::Migrator;
use sqlx_postgres::{PgPool, PgPoolOptions};
use tokio::net::TcpListener;
use utoipa::{
    openapi::security::{Http, HttpAuthScheme, SecurityScheme},
    Modify, OpenApi, ToSchema,
};

use budget::{AgentBudget, BudgetLimit};
use inspections::{DeclaredPayment, InspectTransaction, InspectionDenial, TransactionInspection};

/// About one minute of slots.
const DEFAULT_POLICY_MAX_LAG_SLOTS: u64 = 150;
use identity::{AgentIdentity, RegisterAgent};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
enum HealthStatus {
    Ok,
}

#[derive(Serialize, ToSchema)]
struct Health {
    #[schema(inline)]
    status: HealthStatus,
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "TSIX Agent Controls API",
        version = "0.1.0",
        description = "Agent registration, policy, inspection, approvals and execution.",
        contact(name = "TSIX Team 6", url = "https://github.com/dakewamama/TSIX"),
        license(name = "UNLICENSED", identifier = "UNLICENSED"),
    ),
    servers((url = "http://localhost:8081", description = "Local Compose stack")),
    security(),
    tags(
        (name = "health", description = "Service health"),
        (name = "identity", description = "Organization and agent identity"),
        (name = "budget", description = "Agent spending budgets"),
        (name = "inspection", description = "Pre-signature transaction inspection")
    ),
    paths(health, openapi, identity::register_organization, identity::register_agent, identity::get_agent_identity, budget::get_agent_budget, inspections::inspect_transaction),
    components(schemas(Health, RegisterAgent, AgentIdentity, AgentBudget, BudgetLimit, InspectTransaction, DeclaredPayment, TransactionInspection, InspectionDenial)),
    modifiers(&RegistrySecurity),
)]
struct Api;

struct RegistrySecurity;

impl Modify for RegistrySecurity {
    fn modify(&self, spec: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = spec.components.as_mut() {
            components.add_security_scheme(
                "registryBearer",
                SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
            );
        }
    }
}

/// Liveness check
///
/// Returns ok when the process is up. Does not check dependencies.
#[utoipa::path(
    get, path = "/healthz", operation_id = "getHealth", tag = "health",
    responses((status = 200, description = "The service is up", body = Health)),
)]
async fn health() -> Json<Health> {
    Json(Health {
        status: HealthStatus::Ok,
    })
}

/// OpenAPI contract
///
/// Returns the OpenAPI contract for this service.
#[utoipa::path(
    get, path = "/openapi.yaml", operation_id = "getOpenApi", tag = "health",
    responses((status = 200, description = "The OpenAPI contract", body = String, content_type = "application/yaml")),
)]
async fn openapi() -> Result<([(header::HeaderName, &'static str); 1], String), StatusCode> {
    let spec = Api::openapi()
        .to_yaml()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(([(header::CONTENT_TYPE, "application/yaml")], spec))
}

fn app<P: budget::BudgetSource + inspections::PolicyLookup + simulation::Simulator>(
    db: PgPool,
    registry_token: Option<HeaderValue>,
    policy_source: P,
) -> Router {
    let policy_source = Arc::new(policy_source);
    Router::new()
        .route("/healthz", get(health))
        .route("/openapi.yaml", get(openapi))
        .merge(identity::routes(registry_token))
        .merge(budget::routes(db.clone(), policy_source.clone()))
        .merge(inspections::routes(db.clone(), policy_source.clone()))
        .merge(execution::routes(
            db.clone(),
            execution::PgExecutionStore::new(db.clone()),
            policy_source,
            execution::UnconfiguredSigner,
            execution::UnconfiguredSubmitter,
        ))
        .merge(approvals::routes(
            db.clone(),
            approvals::PgApprovalStore::new(db.clone()),
            None,
        ))
        .with_state(db)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let verify_organization = match args.as_slice() {
        [] => None,
        [command, organization] if command == "audit-verify" => Some(organization),
        _ => {
            return Err(io::Error::other("usage: agent-control [audit-verify ORGANIZATION]").into())
        }
    };
    let database_url = env::var("AGENT_CONTROL_DATABASE_URL")?;
    let db = PgPoolOptions::new()
        .connect(&database_url)
        .await
        .map_err(|_| io::Error::other("could not connect to the Agent Control database"))?;
    if let Some(organization) = verify_organization {
        let verified = audit::verify(&db, organization).await?;
        println!("Verified {verified} audit events.");
        return Ok(());
    }

    let budget_source = match env::var("AGENT_CONTROL_SOLANA_RPC_URL") {
        Ok(url) => {
            let url = policy_mirror::rpc_url(&url)?;
            let bindings = budget::parse_bindings(
                &env::var("AGENT_CONTROL_SWIG_BINDINGS").unwrap_or_default(),
            )?;
            let max_lag = match env::var("AGENT_CONTROL_POLICY_MAX_LAG_SLOTS") {
                Ok(value) => value
                    .parse::<u64>()
                    .map_err(|_| io::Error::other("invalid AGENT_CONTROL_POLICY_MAX_LAG_SLOTS"))?,
                Err(env::VarError::NotPresent) => DEFAULT_POLICY_MAX_LAG_SLOTS,
                Err(_) => {
                    return Err(
                        io::Error::other("invalid AGENT_CONTROL_POLICY_MAX_LAG_SLOTS").into(),
                    )
                }
            };
            let allow_localnet = match env::var("AGENT_CONTROL_SOLANA_LOCALNET") {
                Ok(value) if value == "true" => true,
                Ok(value) if value == "false" => false,
                Err(env::VarError::NotPresent) => false,
                _ => return Err(io::Error::other("invalid AGENT_CONTROL_SOLANA_LOCALNET").into()),
            };
            let roles = bindings.iter().map(|b| (b.account, b.role)).collect();
            let (source, cluster) =
                policy_mirror::RpcPolicySource::connect(url, roles, allow_localnet).await?;
            eprintln!("policy mirror reads Solana {cluster:?}");
            Some(budget::MirrorBudget::new(source, &bindings, max_lag)?)
        }
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err(io::Error::other("invalid AGENT_CONTROL_SOLANA_RPC_URL").into()),
    };

    let addr = env::var("AGENT_CONTROL_ADDR").unwrap_or_else(|_| "0.0.0.0:8081".into());
    let registry_token = match env::var("AGENT_CONTROL_REGISTRY_TOKEN") {
        Ok(token) if !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()) => {
            Some(HeaderValue::from_str(&token)?)
        }
        Err(env::VarError::NotPresent) => None,
        _ => return Err(io::Error::other("invalid AGENT_CONTROL_REGISTRY_TOKEN").into()),
    };
    let migration_dir = env::var("AGENT_CONTROL_MIGRATIONS_DIR")
        .unwrap_or_else(|_| "services/agent-control/migrations".into());
    let migrator = Migrator::new(Path::new(&migration_dir)).await?;
    migrator.run(&db).await?;
    let listener = TcpListener::bind(&addr).await?;
    eprintln!("agent-control listening on {}", listener.local_addr()?);
    let chain_event_secret = match env::var("AGENT_CONTROL_CHAIN_EVENT_SECRET") {
        Ok(secret) => Some(secret),
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err(io::Error::other("invalid Agent Control chain event secret").into()),
    };
    let inbox = chain_events::routes(db.clone(), chain_event_secret.as_deref())?;
    axum::serve(
        listener,
        app(db, registry_token, budget_source).merge(inbox),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{SocketAddr, TcpStream},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    async fn serve(
        db: PgPool,
        token: Option<HeaderValue>,
    ) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async {
            axum::serve(
                listener,
                app(
                    db,
                    token,
                    None::<budget::MirrorBudget<policy_mirror::RpcPolicySource>>,
                ),
            )
            .await
            .unwrap()
        });
        (addr, server)
    }

    async fn exchange(
        addr: SocketAddr,
        method: &str,
        path: &str,
        extra_headers: &str,
        body: &str,
    ) -> String {
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n{extra_headers}\r\n{body}",
            body.len()
        );
        tokio::task::spawn_blocking(move || {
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
        .unwrap()
    }

    async fn get_path(path: &'static str) -> String {
        let db = PgPoolOptions::new()
            .connect_lazy("postgres://127.0.0.1/agents")
            .unwrap();
        let (addr, server) = serve(db, None).await;
        let response = exchange(addr, "GET", path, "", "").await;
        server.abort();
        response
    }

    #[tokio::test]
    async fn liveness_responds_without_a_database() {
        let response = get_path("/healthz").await;
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200 "));
        assert!(headers.contains("\r\ncontent-type: application/json\r\n"));
        assert_eq!(body, r#"{"status":"ok"}"#);
    }

    #[tokio::test]
    async fn served_openapi_matches_the_contract_and_annotated_handlers() {
        let response = get_path("/openapi.yaml").await;
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200 "));
        assert!(headers.contains("\r\ncontent-type: application/yaml\r\n"));
        let contract = include_str!("../../../contracts/openapi/agent-control.v1.yaml");
        assert_eq!(body, contract.replace("\r\n", "\n"));
    }

    #[tokio::test]
    async fn malformed_agent_registrations_return_bad_request() {
        let db = PgPoolOptions::new()
            .connect_lazy("postgres://127.0.0.1/agents")
            .unwrap();
        let (addr, server) = serve(db, Some(HeaderValue::from_static("local-registry-test"))).await;
        let auth = "Authorization: Bearer local-registry-test\r\n";
        let json =
            "Authorization: Bearer local-registry-test\r\nContent-Type: application/json\r\n";
        for (headers, body) in [
            (json, r#"{"wallet":"a","request_key":"b","extra":1}"#),
            (json, r#"{"wallet":"a"}"#),
            (json, "{"),
            (auth, r#"{"wallet":"a","request_key":"b"}"#),
        ] {
            let response = exchange(
                addr,
                "PUT",
                "/v1/organizations/org/agents/agent",
                headers,
                body,
            )
            .await;
            assert!(response.starts_with("HTTP/1.1 400 "), "{body}: {response}");
        }
        server.abort();
    }

    #[tokio::test]
    #[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
    async fn registry_and_signed_requests_use_persistent_replay_protection() {
        use ed25519_dalek::{Signer, SigningKey};
        use sha2::{Digest, Sha256};

        let url = env::var("AGENT_CONTROL_TEST_DATABASE_URL").unwrap();
        let db = PgPoolOptions::new().connect(&url).await.unwrap();
        Migrator::new(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/migrations"
        )))
        .await
        .unwrap()
        .run(&db)
        .await
        .unwrap();
        let (addr, server) = serve(
            db.clone(),
            Some(HeaderValue::from_static("local-registry-test")),
        )
        .await;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let org = format!("test-{}", now.as_nanos());
        let org_path = format!("/v1/organizations/{org}");
        let agent_path = format!("{org_path}/agents/worker");
        let operator_headers =
            "Authorization: Bearer local-registry-test\r\nContent-Type: application/json\r\n";
        let status = |response: &str| {
            response
                .split_whitespace()
                .nth(1)
                .unwrap()
                .parse::<u16>()
                .unwrap()
        };
        let key = SigningKey::from_bytes(&[13; 32]);
        let wallet = bs58::encode([21; 32]).into_string();
        let request_key = bs58::encode(key.verifying_key().to_bytes()).into_string();
        let registration = format!(r#"{{"wallet":"{wallet}","request_key":"{request_key}"}}"#);
        assert_eq!(status(&exchange(addr, "PUT", &org_path, "", "").await), 401);
        assert_eq!(
            status(&exchange(addr, "PUT", &agent_path, operator_headers, &registration).await),
            404
        );
        assert_eq!(
            status(&exchange(addr, "PUT", &org_path, operator_headers, "").await),
            204
        );
        for _ in 0..2 {
            assert_eq!(
                status(&exchange(addr, "PUT", &agent_path, operator_headers, &registration).await),
                204
            );
        }
        let changed = registration.replace(&wallet, &bs58::encode([22; 32]).into_string());
        assert_eq!(
            status(&exchange(addr, "PUT", &agent_path, operator_headers, &changed).await),
            409
        );

        let signed = |seconds, nonce| {
            let hash = Sha256::digest([]);
            let canonical =
                format!("tsix-agent-request-v1\nGET\n{agent_path}\n{hash:x}\n{seconds}\n{nonce}");
            let signature = bs58::encode(key.sign(canonical.as_bytes()).to_bytes()).into_string();
            format!("X-TSIX-Timestamp: {seconds}\r\nX-TSIX-Nonce: {nonce}\r\nX-TSIX-Signature: {signature}\r\n")
        };
        let expiring = signed(now.as_secs() - 301, "stale_local_test");
        assert_eq!(
            status(&exchange(addr, "GET", &agent_path, &expiring, "").await),
            401
        );
        let future = signed(now.as_secs() + 330, "future_local_test");
        assert_eq!(
            status(&exchange(addr, "GET", &agent_path, &future, "").await),
            401
        );
        let fresh = signed(now.as_secs(), "fresh_local_test");
        let (first, second) = tokio::join!(
            exchange(addr, "GET", &agent_path, &fresh, ""),
            exchange(addr, "GET", &agent_path, &fresh, ""),
        );
        let mut statuses = [status(&first), status(&second)];
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 401]);
        let success = if status(&first) == 200 {
            &first
        } else {
            &second
        };
        assert!(success.contains(&format!(r#""wallet":"{wallet}""#)));
        assert!(success.contains(r#""registration_grants_transfer":false"#));
        server.abort();
        let (restarted, server) = serve(db.clone(), None).await;
        assert_eq!(
            status(&exchange(restarted, "GET", &agent_path, &fresh, "").await),
            401
        );
        server.abort();
        assert_eq!(audit::verify(&db, &org).await.unwrap(), 3);
    }
}
