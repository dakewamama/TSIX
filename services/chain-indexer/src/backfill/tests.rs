use std::{
    env,
    path::Path,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{extract::State, routing::post, Json, Router};
use sqlx_core::{migrate::Migrator, query_as::query_as};
use sqlx_postgres::PgPoolOptions;
use tokio::net::TcpListener;

use super::*;

#[derive(Default)]
struct History {
    entries: Vec<Value>,
    transactions: Vec<Value>,
    unavailable: Option<String>,
}

async fn rpc(
    State(history): State<Arc<Mutex<History>>>,
    Json(request): Json<Value>,
) -> Json<Value> {
    let history = history.lock().unwrap();
    let args = &request["params"];
    assert_eq!(args[1]["commitment"], "finalized");
    let result = match request["method"].as_str().unwrap() {
        "getSignaturesForAddress" => {
            let offset = args[1]["before"].as_str().map_or(0, |before| {
                history
                    .entries
                    .iter()
                    .position(|entry| entry["signature"] == before)
                    .unwrap()
                    + 1
            });
            let limit = args[1]["limit"].as_u64().unwrap() as usize;
            json!(history
                .entries
                .iter()
                .skip(offset)
                .take(limit)
                .collect::<Vec<_>>())
        }
        "getTransaction" => {
            assert_eq!(args[1]["encoding"], "jsonParsed");
            assert_eq!(args[1]["maxSupportedTransactionVersion"], 0);
            if args[0].as_str() == history.unavailable.as_deref() {
                Value::Null
            } else {
                history
                    .transactions
                    .iter()
                    .find(|tx| tx["transaction"]["signatures"][0] == args[0])
                    .unwrap()
                    .clone()
            }
        }
        method => panic!("unexpected RPC method {method}"),
    };
    Json(json!({"jsonrpc":"2.0", "id":1, "result":result}))
}

#[tokio::test]
#[ignore = "requires CHAIN_INDEXER_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn restart_recovers_paginated_history_and_retries_unavailable_transactions() {
    let db = PgPoolOptions::new()
        .connect(&env::var("CHAIN_INDEXER_TEST_DATABASE_URL").unwrap())
        .await
        .unwrap();
    Migrator::new(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/migrations"
    )))
    .await
    .unwrap()
    .run(&db)
    .await
    .unwrap();
    let run = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let signature = |n| {
        let mut bytes = [n; 64];
        bytes[..16].copy_from_slice(&run.to_be_bytes());
        bs58::encode(bytes).into_string()
    };
    let checkpoint = signature(1);
    let old_entry =
        json!({"signature":checkpoint, "slot":1, "err":{"InstructionError":[0,"Custom"]}});
    let history = Arc::new(Mutex::new(History {
        entries: vec![old_entry.clone()],
        ..History::default()
    }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let app = Router::new()
        .route("/", post(rpc))
        .with_state(history.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let network = Network::SolanaDevnet;
    let runner = || {
        let mut worker = Backfill::new(
            Queue::new(db.clone(), network),
            Client::new(),
            endpoint.clone(),
            network,
        );
        worker.program = format!("fixture-{run}");
        worker
    };
    let worker = runner();
    worker.scan_page().await.unwrap();
    worker.scan_page().await.unwrap();
    assert_eq!(
        worker
            .queue
            .backfill_cursor(&worker.program)
            .await
            .unwrap()
            .checkpoint,
        Some(checkpoint.clone())
    );
    drop(worker);

    let mut txs: Vec<Value> = serde_json::from_str(include_str!(
        "../../tests/fixtures/capstone-devnet-raw.json"
    ))
    .unwrap();
    txs.sort_by_key(|tx| std::cmp::Reverse(tx["slot"].as_u64().unwrap()));
    let newest = signature(2);
    let older = signature(3);
    let newest_slot = txs[0]["slot"].as_i64().unwrap();
    let older_slot = txs[1]["slot"].as_i64().unwrap();
    txs[0]["transaction"]["signatures"][0] = json!(newest);
    txs[1]["transaction"]["signatures"][0] = json!(older);
    let mut entries = vec![json!({"signature":newest,"slot":newest_slot,"err":null})];
    entries.extend((10..19).map(|n| json!({"signature":signature(n),"slot":newest_slot,"err":{"InstructionError":[0,"Custom"]}})));
    entries.push(json!({"signature":older,"slot":older_slot,"err":null}));
    entries.push(old_entry);
    *history.lock().unwrap() = History {
        entries,
        transactions: txs,
        unavailable: Some(older.clone()),
    };

    let worker = runner();
    worker.scan_page().await.unwrap();
    let midway = worker.queue.backfill_cursor(&worker.program).await.unwrap();
    assert_eq!(midway.checkpoint, Some(checkpoint));
    assert_eq!(midway.head.as_deref(), Some(newest.as_str()));
    assert_eq!(midway.before, Some(signature(18)));
    drop(worker);

    let worker = runner();
    assert!(worker.scan_page().await.is_err());
    assert_eq!(
        worker.queue.backfill_cursor(&worker.program).await.unwrap(),
        midway
    );
    history.lock().unwrap().unavailable = None;
    worker.scan_page().await.unwrap();
    let completed = worker.queue.backfill_cursor(&worker.program).await.unwrap();
    assert_eq!(completed.checkpoint.as_deref(), Some(newest.as_str()));
    assert_eq!(completed.head, None);
    assert_eq!(completed.before, None);
    worker
        .queue
        .advance_backfill(&worker.program, &midway)
        .await
        .unwrap();
    worker.scan_page().await.unwrap();
    assert_eq!(
        worker.queue.backfill_cursor(&worker.program).await.unwrap(),
        completed
    );
    for (sig, slot) in [(&newest, newest_slot), (&older, older_slot)] {
        worker
            .queue
            .publish(sig, slot, &["confirmed", "finalized"], true)
            .await
            .unwrap();
    }
    let (count,): (i64,) = query_as(
        "SELECT count(*) FROM chain_indexer.deliveries
         JOIN chain_indexer.events USING (network, event_id)
         WHERE network = 'solana-devnet' AND signature IN ($1, $2)",
    )
    .bind(newest)
    .bind(older)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(count, 8);
    server.abort();
}
