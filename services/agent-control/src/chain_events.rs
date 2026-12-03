use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::post,
    Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::Sha256;
use sqlx_core::{query::query, query_as::query_as};
use sqlx_postgres::PgPool;

#[derive(Clone)]
struct Inbox {
    db: PgPool,
    key: Vec<u8>,
}

pub fn routes(db: PgPool, secret: Option<&str>) -> Result<Router, io::Error> {
    let Some(secret) = secret else {
        return Ok(Router::new());
    };
    let key = secret
        .strip_prefix("whsec_")
        .and_then(|value| STANDARD.decode(value).ok())
        .filter(|key| key.len() >= 24)
        .ok_or_else(|| io::Error::other("invalid Agent Control chain event secret"))?;
    Ok(Router::new()
        .route(
            "/internal/chain-events",
            post(receive).layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .with_state(Inbox { db, key }))
}

#[derive(Deserialize)]
struct Delivery {
    commitment: String,
    event: Event,
}

#[derive(Deserialize)]
struct Event {
    network: String,
    #[serde(rename = "type")]
    kind: String,
    version: u8,
}

async fn receive(
    State(inbox): State<Inbox>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, StatusCode> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .as_secs();
    let id = authenticated_id(&inbox.key, &headers, &body, now).ok_or(StatusCode::UNAUTHORIZED)?;
    let delivery: Delivery =
        serde_json::from_slice(&body).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    if !matches!(delivery.commitment.as_str(), "confirmed" | "finalized")
        || id.rsplit_once('-').map(|(_, suffix)| suffix) != Some(delivery.commitment.as_str())
        || !matches!(
            delivery.event.network.as_str(),
            "solana-devnet" | "solana-localnet"
        )
        || !matches!(
            delivery.event.kind.as_str(),
            "agent_registered" | "payment_executed"
        )
        || delivery.event.version != 1
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let stored = query(
        "INSERT INTO agent_control.chain_event_inbox (delivery_id, body)
         VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(body.as_ref())
    .execute(&inbox.db)
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if stored.rows_affected() == 0 {
        let (matches,): (bool,) = query_as(
            "SELECT body = $2 FROM agent_control.chain_event_inbox WHERE delivery_id = $1",
        )
        .bind(id)
        .bind(body.as_ref())
        .fetch_one(&inbox.db)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if !matches {
            return Err(StatusCode::CONFLICT);
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

fn authenticated_id<'a>(
    key: &[u8],
    headers: &'a HeaderMap,
    body: &[u8],
    now: u64,
) -> Option<&'a str> {
    let header = |name| {
        let mut values = headers.get_all(name).iter();
        let value = values.next()?.to_str().ok()?;
        values.next().is_none().then_some(value)
    };
    let id = header("webhook-id")?;
    let timestamp = header("webhook-timestamp")?;
    let seconds: u64 = timestamp.parse().ok()?;
    let (digest, commitment) = id.rsplit_once('-')?;
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || !matches!(commitment, "confirmed" | "finalized")
        || timestamp != seconds.to_string()
        || now.abs_diff(seconds) > 300
    {
        return None;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(key).ok()?;
    mac.update(format!("{id}.{timestamp}.").as_bytes());
    mac.update(body);
    let verified = header("webhook-signature")?
        .split_ascii_whitespace()
        .filter_map(|value| value.strip_prefix("v1,"))
        .filter_map(|signature| STANDARD.decode(signature).ok())
        .any(|signature| mac.clone().verify_slice(&signature).is_ok());
    verified.then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn signature_covers_the_exact_body_and_expires() {
        let id = format!("{}-confirmed", "a".repeat(64));
        let timestamp = 1_796_300_000;
        let body = br#"{"commitment":"confirmed"}"#;
        let key = [9; 32];
        let mut signer = Hmac::<Sha256>::new_from_slice(&key).unwrap();
        signer.update(format!("{id}.{timestamp}.").as_bytes());
        signer.update(body);
        let signature = format!("v1,{}", STANDARD.encode(signer.finalize().into_bytes()));
        let mut headers = HeaderMap::new();
        headers.insert("webhook-id", HeaderValue::from_str(&id).unwrap());
        headers.insert(
            "webhook-timestamp",
            HeaderValue::from_str(&timestamp.to_string()).unwrap(),
        );
        headers.insert(
            "webhook-signature",
            HeaderValue::from_str(&signature).unwrap(),
        );
        assert_eq!(
            authenticated_id(&key, &headers, body, timestamp),
            Some(id.as_str())
        );
        assert_eq!(
            authenticated_id(&key, &headers, body, timestamp + 301),
            None
        );
        assert_eq!(authenticated_id(&key, &headers, b"{}", timestamp), None);
    }
}
