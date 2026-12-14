use axum::{http::HeaderMap, http::StatusCode, routing::post, Json, Router};
use ed25519_dalek::{Signer as _, SigningKey};
use serde_json::{json, Value};
use tokio::net::TcpListener;

use super::*;

#[tokio::test]
async fn binding_requires_a_verified_non_root_user() {
    let app = Router::new()
        .route(
            "/public/v1/query/whoami",
            post(|Json(body): Json<Value>| async move {
                Json(json!({
                    "organizationId": body["organizationId"],
                    "organizationName": "Fixture",
                    "userId": "agent",
                    "username": "Agent"
                }))
            }),
        )
        .route(
            "/public/v1/query/get_organization_configs",
            post(|Json(body): Json<Value>| async move {
                let quorum = match body["organizationId"].as_str() {
                    Some("restricted") => json!({"threshold": 1, "userIds": ["operator"]}),
                    Some("root") => json!({"threshold": 1, "userIds": ["agent"]}),
                    _ => Value::Null,
                };
                Json(json!({"configs": {"quorum": quorum}}))
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    let key = TurnkeyP256ApiKey::from_strings(&encode_hex(&[3; 32]), None).unwrap();
    let client = client_builder(key).base_url(base_url).build().unwrap();
    assert_eq!(
        verify_non_root(&client, "restricted", "agent").await,
        Ok(())
    );
    for (org, user) in [
        ("root", "agent"),
        ("missing", "agent"),
        ("restricted", "other"),
    ] {
        assert_eq!(
            verify_non_root(&client, org, user).await,
            Err(SignerError::UnexpectedIdentity)
        );
    }
    server.abort();
}

fn transaction(wallet: &VerifyingKey, program: u8, versioned: bool) -> Vec<u8> {
    let mut tx = vec![0; 1 + SIGNATURE_SIZE];
    tx[0] = 1;
    if versioned {
        tx.push(0x80);
    }
    tx.extend([1, 0, 1, 2]);
    tx.extend(wallet.as_bytes());
    tx.extend([program; 32]);
    tx.extend([7; 32]);
    tx.extend([1, 1, 0, 0]);
    if versioned {
        tx.push(0);
    }
    tx
}

#[tokio::test]
async fn signed_activity_uses_exact_bytes_and_rejects_foreign_program() {
    let key = SigningKey::from_bytes(&[42; 32]);
    let wallet = key.verifying_key();
    let address = bs58::encode(wallet.as_bytes()).into_string();
    let allowed = transaction(&wallet, 2, false);
    let foreign = transaction(&wallet, 3, true);
    let mut signed = allowed.clone();
    signed[1..65].copy_from_slice(&key.sign(&allowed[65..]).to_bytes());
    let expected = encode_hex(&allowed);
    let expected_foreign = encode_hex(&foreign);
    let response = encode_hex(&signed);
    let expected_address = address.clone();
    let app = Router::new().route(
        "/public/v1/submit/sign_transaction",
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let (expected, expected_foreign, response, expected_address) = (
                expected.clone(),
                expected_foreign.clone(),
                response.clone(),
                expected_address.clone(),
            );
            async move {
                assert!(headers.contains_key("x-stamp"));
                assert_eq!(body["organizationId"], "sub-org");
                assert_eq!(body["type"], "ACTIVITY_TYPE_SIGN_TRANSACTION_V2");
                assert_eq!(body["parameters"]["type"], "TRANSACTION_TYPE_SOLANA");
                assert_eq!(body["parameters"]["signWith"], expected_address);
                let tx = &body["parameters"]["unsignedTransaction"];
                if tx == &expected_foreign {
                    return (StatusCode::FORBIDDEN, Json(json!({"code": 7})));
                }
                assert_eq!(tx, &expected);
                (
                    StatusCode::OK,
                    Json(json!({"activity":{
                        "type": "ACTIVITY_TYPE_SIGN_TRANSACTION_V2",
                        "id":"fixture-activity",
                        "organizationId":"sub-org",
                        "fingerprint":"fixture-fingerprint",
                        "status":"ACTIVITY_STATUS_COMPLETED",
                        "result":{"signTransactionResult":{"signedTransaction":response}}
                    }})),
                )
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    let api_key = TurnkeyP256ApiKey::from_strings(&encode_hex(&[3; 32]), None).unwrap();
    let client = client_builder(api_key).base_url(base_url).build().unwrap();
    let signer = TurnkeySigner {
        client,
        suborganization_id: "sub-org".into(),
        wallet_address: address,
        wallet_key: wallet,
    };
    let result = signer.sign(&allowed).await.unwrap();
    assert_eq!(result.transaction, signed);
    assert_eq!(result.activity_id, "fixture-activity");
    assert!(matches!(
        signer.sign(&foreign).await,
        Err(SignerError::Rejected)
    ));
    server.abort();
}

#[test]
fn signed_response_preserves_message_and_checks_wallet_signature() {
    let key = SigningKey::from_bytes(&[42; 32]);
    let wallet = key.verifying_key();
    let original = transaction(&wallet, 2, true);
    let (message_start, signature_start) = signer_offsets(&original, &wallet).unwrap();
    assert_eq!((message_start, signature_start), (65, 1));
    let mut signed = original.clone();
    signed[1..65].copy_from_slice(&key.sign(&original[65..]).to_bytes());
    assert_eq!(verify_signature(&original, &signed, 65, 1, &wallet), Ok(()));
    assert!(signer_offsets(&signed, &wallet).is_none());
    signed[1] ^= 1;
    assert_eq!(
        verify_signature(&original, &signed, 65, 1, &wallet),
        Err(SignerError::InvalidResponse)
    );
    signed[1] ^= 1;
    signed[65] ^= 1;
    assert_eq!(
        verify_signature(&original, &signed, 65, 1, &wallet),
        Err(SignerError::InvalidResponse)
    );
    assert_eq!(
        signing_error(TurnkeyClientError::ExceededRetries(0)),
        SignerError::Unresolved
    );
    assert_eq!(
        signing_error(TurnkeyClientError::ActivityRequiresApproval(
            "activity".into()
        )),
        SignerError::RequiresApproval
    );
}
