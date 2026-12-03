mod helius;

use std::{env, io};

use axum::{
    extract::{Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use serde_json::json;
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;

use helius::{ChainEvent, Network, Transaction};

async fn authorize(
    State(expected): State<Option<HeaderValue>>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let expected = expected.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let mut headers = request.headers().get_all(header::AUTHORIZATION).iter();
    let supplied = headers.next().ok_or(StatusCode::UNAUTHORIZED)?;
    if headers.next().is_some() || !bool::from(supplied.as_bytes().ct_eq(expected.as_bytes())) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(next.run(request).await)
}

async fn ingest(
    State(network): State<Network>,
    Json(batch): Json<Vec<Transaction>>,
) -> Result<Json<Vec<ChainEvent>>, (StatusCode, &'static str)> {
    helius::decode(&batch, network)
        .map(Json)
        .map_err(|reason| (StatusCode::UNPROCESSABLE_ENTITY, reason))
}

fn app(network: Network, auth: Option<HeaderValue>) -> Router {
    Router::new()
        .route(
            "/webhooks/helius",
            post(ingest).route_layer(middleware::from_fn_with_state(auth, authorize)),
        )
        .route("/healthz", get(|| async { Json(json!({"status": "ok"})) }))
        .with_state(network)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = env::var("CHAIN_INDEXER_ADDR").unwrap_or_else(|_| "0.0.0.0:8082".into());
    let network = match env::var("CHAIN_INDEXER_NETWORK").as_deref() {
        Ok("solana-devnet") => Network::SolanaDevnet,
        Ok("solana-localnet") | Err(env::VarError::NotPresent) => Network::SolanaLocalnet,
        _ => return Err(io::Error::other("invalid CHAIN_INDEXER_NETWORK").into()),
    };
    let auth = match env::var("CHAIN_INDEXER_WEBHOOK_AUTHORIZATION") {
        Ok(value) if !value.trim().is_empty() => Some(HeaderValue::from_str(&value)?),
        Err(env::VarError::NotPresent) => None,
        _ => return Err(io::Error::other("invalid CHAIN_INDEXER_WEBHOOK_AUTHORIZATION").into()),
    };
    let listener = TcpListener::bind(&addr).await?;
    eprintln!("chain-indexer listening on {}", listener.local_addr()?);
    axum::serve(listener, app(network, auth)).await?;
    Ok(())
}
