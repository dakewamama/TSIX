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
use serde::{Deserialize, Deserializer};
use sha2::Sha256;
use sqlx_core::{query::query, query_as::query_as};
use sqlx_postgres::PgPool;

use crate::{
    inspection::Address,
    policy_mirror::{Commitment, IngestOutcome, PolicyAccountChange, PolicyMirrorFeed, Slot},
};

#[derive(Clone)]
struct Inbox {
    db: PgPool,
    key: Vec<u8>,
    mirror: Option<PolicyMirrorFeed>,
}

pub fn routes(db: PgPool, secret: Option<&str>) -> Result<Router, io::Error> {
    build_routes(db, secret, None)
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn routes_with_mirror(
    db: PgPool,
    secret: Option<&str>,
    mirror: PolicyMirrorFeed,
) -> Result<Router, io::Error> {
    build_routes(db, secret, Some(mirror))
}

fn build_routes(
    db: PgPool,
    secret: Option<&str>,
    mirror: Option<PolicyMirrorFeed>,
) -> Result<Router, io::Error> {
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
        .with_state(Inbox { db, key, mirror }))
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
    #[serde(default)]
    slot: Option<String>,
    #[serde(default)]
    data: serde_json::Value,
}

#[derive(Deserialize)]
struct PolicyAccountChangedPayload {
    account: String,
    #[serde(deserialize_with = "deserialize_u64_or_string")]
    slot: u64,
    commitment: String,
    data_base64: String,
    #[serde(deserialize_with = "deserialize_u64_or_string")]
    lamports: u64,
}

fn deserialize_u64_or_string<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Number(u64),
        Text(String),
    }
    match Value::deserialize(deserializer)? {
        Value::Number(value) => Ok(value),
        Value::Text(text) => text.parse::<u64>().map_err(serde::de::Error::custom),
    }
}

fn parse_commitment(value: &str) -> Option<Commitment> {
    match value {
        "confirmed" => Some(Commitment::Confirmed),
        "finalized" => Some(Commitment::Finalized),
        _ => None,
    }
}

fn validate_and_parse(
    id: &str,
    body: &[u8],
) -> Result<(Delivery, Option<PolicyAccountChange>), StatusCode> {
    let delivery: Delivery =
        serde_json::from_slice(body).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let Some(commitment) = parse_commitment(&delivery.commitment) else {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    };
    if id.rsplit_once('-').map(|(_, suffix)| suffix) != Some(delivery.commitment.as_str())
        || !matches!(
            delivery.event.network.as_str(),
            "solana-devnet" | "solana-localnet"
        )
        || !matches!(
            delivery.event.kind.as_str(),
            "agent_registered" | "payment_executed" | "policy_account_changed"
        )
        || delivery.event.version != 1
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let policy_change = if delivery.event.kind == "policy_account_changed" {
        let payload: PolicyAccountChangedPayload = serde_json::from_value(delivery.event.data.clone())
            .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
        if payload.slot == 0
            || payload.commitment != delivery.commitment
            || delivery
                .event
                .slot
                .as_deref()
                .is_some_and(|event_slot| event_slot != payload.slot.to_string())
        {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
        let account_bytes: [u8; 32] = bs58::decode(&payload.account)
            .into_vec()
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
        let data = STANDARD
            .decode(&payload.data_base64)
            .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
        Some(PolicyAccountChange {
            account: Address(account_bytes),
            slot: Slot(payload.slot),
            commitment,
            data,
            lamports: payload.lamports,
        })
    } else {
        None
    };
    Ok((delivery, policy_change))
}

fn apply_to_mirror(
    mirror: &PolicyMirrorFeed,
    delivery: &Delivery,
    policy_change: Option<&PolicyAccountChange>,
) -> Result<Option<IngestOutcome>, StatusCode> {
    if let Some(change) = policy_change {
        let outcome = mirror
            .ingest(change)
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        return Ok(Some(outcome));
    }
    if delivery.commitment == "finalized" {
        if let Some(slot) = delivery
            .event
            .slot
            .as_deref()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|slot| *slot > 0)
        {
            mirror
                .observe(Slot(slot))
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        }
    }
    Ok(None)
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
    let (delivery, policy_change) = validate_and_parse(id, &body)?;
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
    if let Some(ref mirror) = inbox.mirror {
        apply_to_mirror(mirror, &delivery, policy_change.as_ref())?;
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

    fn sign_delivery(key: &[u8], id: &str, timestamp: u64, body: &[u8]) -> HeaderMap {
        let mut signer = Hmac::<Sha256>::new_from_slice(key).unwrap();
        signer.update(format!("{id}.{timestamp}.").as_bytes());
        signer.update(body);
        let signature = format!("v1,{}", STANDARD.encode(signer.finalize().into_bytes()));
        let mut headers = HeaderMap::new();
        headers.insert("webhook-id", HeaderValue::from_str(id).unwrap());
        headers.insert(
            "webhook-timestamp",
            HeaderValue::from_str(&timestamp.to_string()).unwrap(),
        );
        headers.insert(
            "webhook-signature",
            HeaderValue::from_str(&signature).unwrap(),
        );
        headers
    }

    fn policy_delivery_body(
        commitment: &str,
        account: &str,
        slot: u64,
        data: &[u8],
        lamports: u64,
    ) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "commitment": commitment,
            "event": {
                "type": "policy_account_changed",
                "version": 1,
                "network": "solana-devnet",
                "program": "swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB",
                "signature": bs58::encode([0x42; 64]).into_string(),
                "slot": slot.to_string(),
                "source": {
                    "kind": "account_update",
                    "account_index": 0
                },
                "data": {
                    "account": account,
                    "slot": slot.to_string(),
                    "commitment": commitment,
                    "data_base64": STANDARD.encode(data),
                    "lamports": lamports.to_string()
                }
            }
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn policy_account_changed_converges_mirror_rejects_stale_and_falls_back_past_max_lag() {
        use std::{
            collections::HashMap,
            future::Future,
            sync::{
                atomic::{AtomicUsize, Ordering},
                Arc, Mutex,
            },
        };

        use crate::policy_mirror::{
            read_policy,
            swig_account::tests::{agent_account, swig_account, AGENT},
            AccountSnapshot, PolicyMirror, PolicySource, PolicyState, Read, Refusal, SourceError,
        };
        use crate::swig::Actions;

        struct StubRpc {
            calls: AtomicUsize,
            reply: AccountSnapshot,
        }

        impl PolicySource for StubRpc {
            fn read_finalized(
                &self,
                _account: Address,
            ) -> impl Future<Output = Result<AccountSnapshot, SourceError>> + Send {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let reply = self.reply.clone();
                async move { Ok(reply) }
            }
        }

        let account = Address([0x5a; 32]);
        let account_b58 = bs58::encode(account.0).into_string();
        let key = [7u8; 32];
        let timestamp = 1_796_300_100;
        let max_lag = 5;

        let mirror = Arc::new(Mutex::new(PolicyMirror::new(max_lag, Slot(100), 4).unwrap()));
        let feed = PolicyMirrorFeed::new(mirror.clone(), HashMap::from([(account, AGENT)]));
        let rpc = StubRpc {
            calls: AtomicUsize::new(0),
            reply: AccountSnapshot {
                account,
                slot: Slot(200),
                commitment: Commitment::Finalized,
                state: PolicyState::Revoked,
            },
        };

        // 1. Confirmed delivery is ignored and does not enter the mirror.
        let confirmed_body =
            policy_delivery_body("confirmed", &account_b58, 105, &agent_account(), 3_000_000);
        let confirmed_id = format!("{}-confirmed", "1".repeat(64));
        let confirmed_headers = sign_delivery(&key, &confirmed_id, timestamp, &confirmed_body);
        let id = authenticated_id(&key, &confirmed_headers, &confirmed_body, timestamp).unwrap();
        let (delivery, change) = validate_and_parse(id, &confirmed_body).unwrap();
        assert_eq!(
            apply_to_mirror(&feed, &delivery, change.as_ref()),
            Ok(Some(IngestOutcome::IgnoredNotFinalized))
        );
        assert_eq!(mirror.lock().unwrap().cached(&account), None);

        // 2. Finalized delivery converges the mirror immediately without RPC.
        let finalized_body =
            policy_delivery_body("finalized", &account_b58, 105, &agent_account(), 3_000_000);
        let finalized_id = format!("{}-finalized", "2".repeat(64));
        let finalized_headers = sign_delivery(&key, &finalized_id, timestamp, &finalized_body);
        let id = authenticated_id(&key, &finalized_headers, &finalized_body, timestamp).unwrap();
        let (delivery, change) = validate_and_parse(id, &finalized_body).unwrap();
        assert_eq!(
            apply_to_mirror(&feed, &delivery, change.as_ref()),
            Ok(Some(IngestOutcome::Applied))
        );

        // Advance watermark within <= max_lag (105 + 5 = 110): served from mirror, 0 RPC calls.
        feed.observe(Slot(110)).unwrap();
        let read = read_policy(&mirror, &rpc, account).await;
        assert!(matches!(
            read,
            Read::Mirror {
                snapshot: AccountSnapshot {
                    slot: Slot(105),
                    state: PolicyState::Active(_),
                    ..
                },
                watermark: Slot(110),
            }
        ));
        assert!(read.authorize().is_ok());
        assert_eq!(rpc.calls.load(Ordering::SeqCst), 0);

        // 3. Stale/out-of-order finalized event (slot 104 <= 105) is rejected cleanly.
        let revoked_bytes = swig_account(2, &[(1, &[0x22; 32], 0, Actions::new().all())]);
        let stale_body =
            policy_delivery_body("finalized", &account_b58, 104, &revoked_bytes, 3_000_000);
        let stale_id = format!("{}-finalized", "3".repeat(64));
        let (delivery, change) = validate_and_parse(&stale_id, &stale_body).unwrap();
        assert_eq!(
            apply_to_mirror(&feed, &delivery, change.as_ref()),
            Ok(Some(IngestOutcome::IgnoredStaleSlot))
        );
        assert_eq!(mirror.lock().unwrap().cached(&account).unwrap().slot, Slot(105));

        // 4. Watermark advances past max_lag (105 + 5 < 111): RPC fallback activates.
        feed.observe(Slot(111)).unwrap();
        let read = read_policy(&mirror, &rpc, account).await;
        assert_eq!(rpc.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            read,
            Read::Rpc {
                snapshot: AccountSnapshot {
                    account,
                    slot: Slot(200),
                    commitment: Commitment::Finalized,
                    state: PolicyState::Revoked,
                },
                watermark: Slot(111),
                divergent: true,
            }
        );
        assert_eq!(read.authorize(), Err(Refusal::Revoked));

        // 5. Closed account delivery at slot 205 converges to Closed.
        let closed_body = policy_delivery_body("finalized", &account_b58, 205, &[], 0);
        let closed_id = format!("{}-finalized", "4".repeat(64));
        let (delivery, change) = validate_and_parse(&closed_id, &closed_body).unwrap();
        assert_eq!(
            apply_to_mirror(&feed, &delivery, change.as_ref()),
            Ok(Some(IngestOutcome::Applied))
        );
        let read = read_policy(&mirror, &rpc, account).await;
        assert_eq!(rpc.calls.load(Ordering::SeqCst), 1);
        assert_eq!(read.authorize(), Err(Refusal::Closed));
    }

    #[test]
    fn policy_account_changed_rejects_malformed_payloads() {
        let account_b58 = bs58::encode([0x5a; 32]).into_string();
        let id = format!("{}-finalized", "a".repeat(64));

        // Zero slot rejected.
        let zero_slot = policy_delivery_body("finalized", &account_b58, 0, &[], 0);
        assert_eq!(
            validate_and_parse(&id, &zero_slot).err(),
            Some(StatusCode::UNPROCESSABLE_ENTITY)
        );

        // Mismatched commitment between delivery envelope and data rejected.
        let mismatched = serde_json::to_vec(&serde_json::json!({
            "commitment": "finalized",
            "event": {
                "type": "policy_account_changed",
                "version": 1,
                "network": "solana-devnet",
                "slot": "100",
                "data": {
                    "account": account_b58,
                    "slot": "100",
                    "commitment": "confirmed",
                    "data_base64": "",
                    "lamports": "0"
                }
            }
        }))
        .unwrap();
        assert_eq!(
            validate_and_parse(&id, &mismatched).err(),
            Some(StatusCode::UNPROCESSABLE_ENTITY)
        );

        // Invalid base64 rejected.
        let bad_b64 = serde_json::to_vec(&serde_json::json!({
            "commitment": "finalized",
            "event": {
                "type": "policy_account_changed",
                "version": 1,
                "network": "solana-devnet",
                "slot": "100",
                "data": {
                    "account": account_b58,
                    "slot": "100",
                    "commitment": "finalized",
                    "data_base64": "%%%bad%%%",
                    "lamports": "1000"
                }
            }
        }))
        .unwrap();
        assert_eq!(
            validate_and_parse(&id, &bad_b64).err(),
            Some(StatusCode::UNPROCESSABLE_ENTITY)
        );
    }

    #[tokio::test]
    async fn routes_with_mirror_builds_inbox_router_and_rejects_short_secret() {
        use std::{
            collections::HashMap,
            sync::{Arc, Mutex},
        };

        use sqlx_postgres::PgPoolOptions;

        use crate::policy_mirror::PolicyMirror;

        let db = PgPoolOptions::new()
            .connect_lazy("postgres://127.0.0.1/agents")
            .unwrap();
        let mirror = Arc::new(Mutex::new(PolicyMirror::new(10, Slot(1), 4).unwrap()));
        let feed = PolicyMirrorFeed::new(mirror, HashMap::new());
        let valid_secret = format!("whsec_{}", STANDARD.encode([9u8; 32]));
        assert!(routes_with_mirror(db.clone(), Some(&valid_secret), feed.clone()).is_ok());
        assert!(routes_with_mirror(db.clone(), None, feed.clone()).is_ok());
        assert!(routes_with_mirror(db, Some("whsec_short"), feed).is_err());
    }
}
