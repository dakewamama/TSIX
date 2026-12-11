use axum::{
    body::Bytes,
    extract::{rejection::JsonRejection, OriginalUri, Path, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::Response,
    routing::{get, put},
    Json, Router,
};
use ed25519_dalek::VerifyingKey;
use serde::{Deserialize, Serialize};
use sqlx_core::{query::query, query_as::query_as};
use sqlx_postgres::PgPool;
use subtle::ConstantTimeEq;
use utoipa::ToSchema;

use crate::request_auth::{decode_base58, Proof};

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisterAgent {
    wallet: String,
    request_key: String,
}

#[derive(Serialize, ToSchema)]
pub struct AgentIdentity {
    organization_id: String,
    agent_id: String,
    wallet: String,
    registration_grants_transfer: bool,
}

pub fn routes(registry_token: Option<HeaderValue>) -> Router<PgPool> {
    Router::new()
        .route(
            "/v1/organizations/{organization_id}",
            put(register_organization),
        )
        .route(
            "/v1/organizations/{organization_id}/agents/{agent_id}",
            put(register_agent),
        )
        .route_layer(middleware::from_fn_with_state(
            registry_token,
            authorize_registry,
        ))
        .route(
            "/v1/organizations/{organization_id}/agents/{agent_id}",
            get(get_agent_identity),
        )
}

async fn authorize_registry(
    State(expected): State<Option<HeaderValue>>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let expected = expected.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let mut values = request.headers().get_all(header::AUTHORIZATION).iter();
    let (scheme, token) = values
        .next()
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.split_once(' '))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if values.next().is_some()
        || !scheme.eq_ignore_ascii_case("bearer")
        || !bool::from(token.as_bytes().ct_eq(expected.as_bytes()))
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(next.run(request).await)
}

pub(crate) fn valid_id(id: &str) -> bool {
    let alphanumeric = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    id.len() <= 64
        && id.bytes().next().is_some_and(alphanumeric)
        && id
            .bytes()
            .all(|b| alphanumeric(b) || matches!(b, b'-' | b'_'))
}

/// Register an organization
///
/// Creates the organization if it does not already exist.
#[utoipa::path(
    put, path = "/v1/organizations/{organization_id}", operation_id = "registerOrganization", tag = "identity",
    params(("organization_id" = String, Path)),
    security(("registryBearer" = [])),
    responses(
        (status = 204, description = "Organization registered"),
        (status = 400, description = "Invalid organization ID"),
        (status = 401, description = "Registry authorization failed"),
        (status = 503, description = "Registry is unavailable")
    ),
)]
pub async fn register_organization(
    State(db): State<PgPool>,
    Path(organization_id): Path<String>,
    body: Bytes,
) -> Result<StatusCode, StatusCode> {
    if !valid_id(&organization_id) || !body.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let unavailable = |_| StatusCode::SERVICE_UNAVAILABLE;
    let mut tx = db.begin().await.map_err(unavailable)?;
    let inserted =
        query("INSERT INTO agent_control.organizations (id) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(&organization_id)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
    if inserted.rows_affected() == 1 {
        crate::audit::append(
            &mut tx,
            &organization_id,
            None,
            "organization_registered",
            "{}",
        )
        .await
        .map_err(unavailable)?;
    }
    tx.commit().await.map_err(unavailable)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Register an agent
///
/// Binds a wallet and request key to an organization-scoped agent ID.
#[utoipa::path(
    put, path = "/v1/organizations/{organization_id}/agents/{agent_id}", operation_id = "registerAgent", tag = "identity",
    params(("organization_id" = String, Path), ("agent_id" = String, Path)),
    request_body = RegisterAgent,
    security(("registryBearer" = [])),
    responses(
        (status = 204, description = "Agent registered"),
        (status = 400, description = "Invalid identity or public key"),
        (status = 401, description = "Registry authorization failed"),
        (status = 404, description = "Organization is unknown"),
        (status = 409, description = "Agent ID already denotes a different identity"),
        (status = 503, description = "Registry is unavailable")
    ),
)]
pub async fn register_agent(
    State(db): State<PgPool>,
    Path((organization_id, agent_id)): Path<(String, String)>,
    agent: Result<Json<RegisterAgent>, JsonRejection>,
) -> Result<StatusCode, StatusCode> {
    let Ok(Json(agent)) = agent else {
        return Err(StatusCode::BAD_REQUEST);
    };
    if !valid_id(&organization_id) || !valid_id(&agent_id) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let wallet = decode_base58::<32>(&agent.wallet).ok_or(StatusCode::BAD_REQUEST)?;
    let request_key = decode_base58::<32>(&agent.request_key).ok_or(StatusCode::BAD_REQUEST)?;
    let key = VerifyingKey::from_bytes(&request_key).map_err(|_| StatusCode::BAD_REQUEST)?;
    if key.is_weak() || wallet == request_key {
        return Err(StatusCode::BAD_REQUEST);
    }
    let unavailable = |_| StatusCode::SERVICE_UNAVAILABLE;
    let mut tx = db.begin().await.map_err(unavailable)?;
    let registered = query(
        "INSERT INTO agent_control.agents (organization_id, id, wallet, request_key)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (organization_id, id) DO NOTHING",
    )
    .bind(&organization_id)
    .bind(&agent_id)
    .bind(wallet.as_slice())
    .bind(request_key.as_slice())
    .execute(&mut *tx)
    .await
    .map_err(|error| {
        if error
            .as_database_error()
            .is_some_and(|reason| reason.is_foreign_key_violation())
        {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        }
    })?;
    if registered.rows_affected() == 1 {
        crate::audit::append(
            &mut tx,
            &organization_id,
            Some(&agent_id),
            "agent_registered",
            "{}",
        )
        .await
        .map_err(unavailable)?;
    } else {
        let same = query(
            "SELECT id FROM agent_control.agents
             WHERE organization_id = $1 AND id = $2 AND wallet = $3 AND request_key = $4",
        )
        .bind(&organization_id)
        .bind(&agent_id)
        .bind(wallet.as_slice())
        .bind(request_key.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if same.is_none() {
            return Err(StatusCode::CONFLICT);
        }
    }
    tx.commit().await.map_err(unavailable)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read the authenticated agent identity
///
/// Verifies the signed request and consumes its nonce. Registration grants no transfer permission.
#[utoipa::path(
    get, path = "/v1/organizations/{organization_id}/agents/{agent_id}", operation_id = "getAgentIdentity", tag = "identity",
    params(
        ("organization_id" = String, Path), ("agent_id" = String, Path),
        ("X-TSIX-Timestamp" = String, Header), ("X-TSIX-Nonce" = String, Header),
        ("X-TSIX-Signature" = String, Header)
    ),
    responses(
        (status = 200, description = "Agent identity", body = AgentIdentity),
        (status = 401, description = "Invalid, expired or replayed authentication"),
        (status = 503, description = "Registry is unavailable")
    ),
)]
pub async fn get_agent_identity(
    State(db): State<PgPool>,
    OriginalUri(uri): OriginalUri,
    Path((organization_id, agent_id)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<AgentIdentity>, StatusCode> {
    if !valid_id(&organization_id) || !valid_id(&agent_id) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let proof = Proof::from_headers(&headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let (wallet, request_key): (Vec<u8>, Vec<u8>) = query_as(
        "SELECT wallet, request_key FROM agent_control.agents WHERE organization_id = $1 AND id = $2",
    )
    .bind(&organization_id)
    .bind(&agent_id)
    .fetch_optional(&db)
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    .ok_or(StatusCode::UNAUTHORIZED)?;
    let bytes = request_key
        .try_into()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let key = VerifyingKey::from_bytes(&bytes).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if method != Method::GET || !proof.verify(&key, &method, &uri, &body) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    proof.reserve(&db, &organization_id, &agent_id).await?;
    Ok(Json(AgentIdentity {
        organization_id,
        agent_id,
        wallet: bs58::encode(wallet).into_string(),
        registration_grants_transfer: false,
    }))
}
