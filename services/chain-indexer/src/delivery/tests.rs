use super::*;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use sqlx_core::{query::query, query_as::query_as};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::{net::TcpListener, task::JoinHandle};

use crate::helius;

#[derive(Clone)]
struct Receiver {
    key: Vec<u8>,
    received: Arc<Mutex<Vec<(String, String)>>>,
    fail_first: bool,
}

async fn receive(State(receiver): State<Receiver>, headers: HeaderMap, body: String) -> StatusCode {
    let value = |name| headers[name].to_str().unwrap();
    let id = value("webhook-id");
    let timestamp: u64 = value("webhook-timestamp").parse().unwrap();
    let signature = STANDARD
        .decode(value("webhook-signature").strip_prefix("v1,").unwrap())
        .unwrap();
    let mut mac = HmacSha256::new_from_slice(&receiver.key).unwrap();
    mac.update(format!("{id}.{timestamp}.{body}").as_bytes());
    mac.verify_slice(&signature).unwrap();
    let event: Value = serde_json::from_str(&body).unwrap();
    let commitment = event["commitment"].as_str().unwrap();
    assert!(id.ends_with(commitment));
    assert_eq!(event["event"]["network"], "solana-localnet");
    let mut received = receiver.received.lock().unwrap();
    received.push((id.to_owned(), commitment.to_owned()));
    if received.len() == 1 && receiver.fail_first {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::NO_CONTENT
    }
}

async fn serve(routes: Router) -> (Url, JoinHandle<()>) {
    let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}", socket.local_addr().unwrap())).unwrap();
    let task = tokio::spawn(async { axum::serve(socket, routes).await.unwrap() });
    (url, task)
}

#[tokio::test]
#[ignore = "requires CHAIN_INDEXER_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn signed_delivery_is_durable_ordered_and_independent_per_consumer() {
    let database_url = env::var("CHAIN_INDEXER_TEST_DATABASE_URL").unwrap();
    let db = PgPoolOptions::new().connect(&database_url).await.unwrap();
    Migrator::new(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/migrations"
    )))
    .await
    .unwrap()
    .run(&db)
    .await
    .unwrap();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut raw: Vec<Value> = serde_json::from_str(include_str!(
        "../../tests/fixtures/capstone-devnet-raw.json"
    ))
    .unwrap();
    let mut slots = HashMap::new();
    for (index, tx) in raw.iter_mut().enumerate() {
        let mut sig = [0x12; 64];
        sig[..16].copy_from_slice(&(unique + index as u128).to_be_bytes());
        let signature = bs58::encode(sig).into_string();
        slots.insert(signature.clone(), tx["slot"].as_i64().unwrap());
        tx["transaction"]["signatures"] = json!([signature]);
    }
    let rpc_slots = slots.clone();
    let (rpc, rpc_task) = serve(Router::new().route("/", post(move |Json(request): Json<Value>| {
        let slots = rpc_slots.clone();
        async move {
            assert_eq!(request["method"], "getSignatureStatuses");
            assert_eq!(request["params"][1]["searchTransactionHistory"], true);
            let slot = slots[request["params"][0][0].as_str().unwrap()];
            Json(json!({"result":{"value":[{"slot":slot,"err":null,"confirmationStatus":"finalized"}]}}))
        }
    }))).await;
    let mut targets = Vec::new();
    let mut receipts = Vec::new();
    let mut receiving_tasks = Vec::new();
    for index in 0..2 {
        let received = Arc::new(Mutex::new(Vec::new()));
        let key = vec![index as u8 + 10; 32];
        let receiver = Receiver {
            key: key.clone(),
            received: received.clone(),
            fail_first: index == 0,
        };
        let (url, task) = serve(Router::new().route("/", post(receive)).with_state(receiver)).await;
        targets.push(Consumer { url, key });
        receipts.push(received);
        receiving_tasks.push(task);
    }

    let batch: Vec<helius::Transaction> = serde_json::from_value(json!(raw)).unwrap();
    let events = helius::decode(&batch, Network::SolanaLocalnet).unwrap();
    let first_process = Queue::new(db.clone(), Network::SolanaLocalnet);
    first_process.stage(&events).await.unwrap();
    first_process.stage(&events).await.unwrap();
    drop(first_process);
    let worker = Worker {
        queue: Queue::new(db.clone(), Network::SolanaLocalnet),
        http: Client::new(),
        rpc,
        consumers: targets.try_into().ok().unwrap(),
    };
    assert!(worker.queue.claim_delivery().await.unwrap().is_none());
    for _ in 0..2 {
        worker.poll_status().await.unwrap();
    }
    for _ in 0..8 {
        worker.send_delivery().await.unwrap();
    }
    assert_eq!(receipts[1].lock().unwrap().len(), 4);
    let failed_id = receipts[0].lock().unwrap()[0].0.clone();
    let event_id = failed_id.strip_suffix("-confirmed").unwrap();
    let (attempts, backed_off): (i64, bool) = query_as(
        "SELECT attempts, next_attempt > now() FROM chain_indexer.deliveries
         WHERE consumer = 'payments-core' AND event_id = $1 AND commitment = 'confirmed'",
    )
    .bind(event_id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((attempts, backed_off), (1, true));
    query("UPDATE chain_indexer.deliveries SET next_attempt = now() WHERE consumer = 'payments-core' AND event_id = $1")
        .bind(event_id).execute(&db).await.unwrap();
    worker.send_delivery().await.unwrap();
    worker.send_delivery().await.unwrap();
    assert!(worker.queue.claim_delivery().await.unwrap().is_none());

    for (index, received) in receipts.iter().enumerate() {
        let mut by_event = HashMap::<&str, Vec<&str>>::new();
        let received = received.lock().unwrap();
        for (id, commitment) in received.iter() {
            by_event
                .entry(id.strip_suffix(&format!("-{commitment}")).unwrap())
                .or_default()
                .push(commitment);
        }
        assert_eq!(by_event.len(), 2);
        for (event, commitments) in by_event {
            if event == event_id && index == 0 {
                assert_eq!(commitments, ["confirmed", "confirmed", "finalized"]);
            } else {
                assert_eq!(commitments, ["confirmed", "finalized"]);
            }
        }
    }
    rpc_task.abort();
    for task in receiving_tasks {
        task.abort();
    }
}
