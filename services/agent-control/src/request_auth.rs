use axum::http::{HeaderMap, Method, StatusCode, Uri};
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
use sqlx_core::{query::query, query_as::query_as};
use sqlx_postgres::PgPool;

use crate::identity::valid_id;

const WINDOW_SECONDS: i64 = 300;

/// Verifies the agent's signed request against its registered request key and consumes the
/// nonce. The caller restricts the method.
pub async fn authenticate(
    db: &PgPool,
    organization_id: &str,
    agent_id: &str,
    method: &Method,
    uri: &Uri,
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
    if !proof.verify(&key, method, uri, body) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    proof.reserve(db, organization_id, agent_id).await
}

pub fn decode_base58<const N: usize>(input: &str) -> Option<[u8; N]> {
    if !(N..=N * 138 / 100 + 1).contains(&input.len()) {
        return None;
    }
    let mut bytes = [0; N];
    (bs58::decode(input).onto(&mut bytes).ok()? == N).then_some(bytes)
}

pub struct Proof<'a> {
    timestamp: i64,
    nonce: &'a str,
    signature: Signature,
}

impl<'a> Proof<'a> {
    pub fn from_headers(headers: &'a HeaderMap) -> Option<Self> {
        let header = |name| {
            let mut values = headers.get_all(name).iter();
            let value = values.next()?.to_str().ok()?;
            if values.next().is_some() {
                return None;
            }
            Some(value)
        };
        let raw_timestamp = header("x-tsix-timestamp")?;
        let timestamp: i64 = raw_timestamp.parse().ok()?;
        let nonce = header("x-tsix-nonce")?;
        if timestamp <= 0
            || timestamp.to_string() != raw_timestamp
            || !(16..=64).contains(&nonce.len())
            || !nonce
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return None;
        }
        let signature = Signature::from_bytes(&decode_base58(header("x-tsix-signature")?)?);
        Some(Self {
            timestamp,
            nonce,
            signature,
        })
    }

    pub fn verify(&self, key: &VerifyingKey, method: &Method, uri: &Uri, body: &[u8]) -> bool {
        let Some(target) = uri.path_and_query() else {
            return false;
        };
        key.verify_strict(
            &signing_message(method, target.as_str(), body, self.timestamp, self.nonce),
            &self.signature,
        )
        .is_ok()
    }

    pub async fn reserve(
        &self,
        db: &PgPool,
        organization: &str,
        agent: &str,
    ) -> Result<(), StatusCode> {
        let unavailable = |_| StatusCode::SERVICE_UNAVAILABLE;
        let mut tx = db.begin().await.map_err(unavailable)?;
        query(
            "DELETE FROM agent_control.request_nonces
               WHERE organization_id = $1 AND agent_id = $2
                 AND expires_at < floor(extract(epoch FROM transaction_timestamp()))::bigint",
        )
        .bind(organization)
        .bind(agent)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        let reserved = query(
            "INSERT INTO agent_control.request_nonces (organization_id, agent_id, nonce, expires_at)
             SELECT $1, $2, $3, $4 + $5
             WHERE $4 BETWEEN floor(extract(epoch FROM transaction_timestamp()))::bigint - $5
                          AND floor(extract(epoch FROM transaction_timestamp()))::bigint + $5
             ON CONFLICT DO NOTHING",
        )
        .bind(organization)
        .bind(agent)
        .bind(self.nonce)
        .bind(self.timestamp)
        .bind(WINDOW_SECONDS)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        if reserved.rows_affected() != 1 {
            return Err(StatusCode::UNAUTHORIZED);
        }
        crate::audit::append(
            &mut tx,
            organization,
            Some(agent),
            "request_authenticated",
            "{}",
        )
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)
    }
}

fn signing_message(
    method: &Method,
    target: &str,
    body: &[u8],
    timestamp: i64,
    nonce: &str,
) -> Vec<u8> {
    let hash = Sha256::digest(body);
    format!("tsix-agent-request-v1\n{method}\n{target}\n{hash:x}\n{timestamp}\n{nonce}")
        .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn signature_binds_method_target_body_timestamp_and_nonce() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let uri: Uri = "/v1/organizations/org/agents/agent?view=identity"
            .parse()
            .unwrap();
        let method = Method::GET;
        let nonce = "local_request_01";
        let timestamp = 1796280000;
        let sig = key.sign(&signing_message(
            &method,
            uri.path_and_query().unwrap().as_str(),
            b"",
            timestamp,
            nonce,
        ));
        let mut proof = Proof {
            timestamp,
            nonce,
            signature: sig,
        };
        assert!(proof.verify(&key.verifying_key(), &method, &uri, b""));
        assert!(!proof.verify(&key.verifying_key(), &Method::PUT, &uri, b""));
        assert!(!proof.verify(
            &key.verifying_key(),
            &method,
            &uri.path().parse().unwrap(),
            b""
        ));
        assert!(!proof.verify(&key.verifying_key(), &method, &uri, b" "));
        proof.timestamp += 1;
        assert!(!proof.verify(&key.verifying_key(), &method, &uri, b""));
        proof.timestamp = timestamp;
        proof.nonce = "local_request_02";
        assert!(!proof.verify(&key.verifying_key(), &method, &uri, b""));
    }
}
