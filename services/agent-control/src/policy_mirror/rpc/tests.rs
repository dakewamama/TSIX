use std::sync::{Arc, Mutex};

use axum::{
    extract::State,
    http::{header, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use tokio::{net::TcpListener, task::JoinHandle};

use super::*;
use crate::policy_mirror::swig_account::{
    decode_role,
    tests::{agent_account, AGENT},
};

pub(crate) type Reply = fn(&Value) -> (u16, Value);

/// A JSON-RPC server on a loopback port that answers with `reply` and records every request.
pub(crate) struct Stub {
    pub url: Url,
    pub requests: Arc<Mutex<Vec<Value>>>,
    server: JoinHandle<()>,
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn answer(
    State((requests, reply)): State<(Arc<Mutex<Vec<Value>>>, Reply)>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let (status, value) = reply(&body);
    requests.lock().unwrap().push(body);
    let status = StatusCode::from_u16(status).unwrap();
    (status, [(header::LOCATION, "/")], Json(value))
}

pub(crate) async fn stub(reply: Reply) -> Stub {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/", post(answer))
        .with_state((requests.clone(), reply));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    Stub {
        url,
        requests,
        server,
    }
}

pub(crate) const ACCOUNT: Address = Address([0x5a; 32]);
pub(crate) const FINALIZED_SLOT: u64 = 412_000_000;
pub(crate) const CONTEXT_SLOT: u64 = 412_000_017;

pub(crate) fn account_value(owner: &str, data: &[u8]) -> Value {
    json!({
        "data": [base64::engine::general_purpose::STANDARD.encode(data), "base64"],
        "executable": false,
        "lamports": 3_000_000,
        "owner": owner,
        "rentEpoch": 18_446_744_073_709_551_615u64,
        "space": data.len(),
    })
}

pub(crate) fn chain(body: &Value, value: Value) -> (u16, Value) {
    let result = match body["method"].as_str() {
        Some("getSlot") => json!(FINALIZED_SLOT),
        Some("getGenesisHash") => json!(DEVNET_GENESIS_HASH),
        Some("getAccountInfo") => {
            json!({"context": {"apiVersion": "3.1.14", "slot": CONTEXT_SLOT}, "value": value})
        }
        _ => return (400, json!({})),
    };
    (200, json!({"jsonrpc": "2.0", "id": 1, "result": result}))
}

pub(crate) fn active_agent(body: &Value) -> (u16, Value) {
    chain(
        body,
        account_value(&SWIG_PROGRAM_ID.to_base58(), &agent_account()),
    )
}

fn source(stub: &Stub) -> RpcPolicySource {
    RpcPolicySource::new(stub.url.clone(), HashMap::from([(ACCOUNT, AGENT)])).unwrap()
}

#[tokio::test]
async fn reads_a_finalized_base64_account_at_the_response_context_slot() {
    let stub = stub(active_agent).await;
    let source = source(&stub);
    assert_eq!(
        source.latest_finalized_slot().await,
        Ok(Slot(FINALIZED_SLOT))
    );
    let snapshot = source.read(ACCOUNT).await.unwrap();
    assert_eq!(
        snapshot,
        AccountSnapshot {
            account: ACCOUNT,
            slot: Slot(CONTEXT_SLOT),
            commitment: Commitment::Finalized,
            state: decode_role(&agent_account(), AGENT, Slot(CONTEXT_SLOT)).unwrap(),
        }
    );
    assert!(matches!(snapshot.state, PolicyState::Active(_)));
    let requests = stub.requests.lock().unwrap().clone();
    assert_eq!(
        requests,
        vec![
            json!({"jsonrpc": "2.0", "id": 1, "method": "getSlot", "params": [{"commitment": "finalized"}]}),
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "getAccountInfo",
                "params": [
                    "75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d",
                    {"commitment": "finalized", "encoding": "base64", "minContextSlot": 412_000_000}
                ]
            }),
        ]
    );
}

#[tokio::test]
async fn a_missing_account_is_closed() {
    let stub = stub(|body| chain(body, Value::Null)).await;
    let snapshot = source(&stub).read(ACCOUNT).await.unwrap();
    assert_eq!(snapshot.state, PolicyState::Closed);
    assert_eq!(snapshot.slot, Slot(CONTEXT_SLOT));
}

#[tokio::test]
async fn failed_or_foreign_reads_are_named_errors() {
    let cases: [(Reply, RpcReadError, SourceError); 7] = [
        (
            |body| {
                chain(
                    body,
                    account_value("11111111111111111111111111111111", &agent_account()),
                )
            },
            RpcReadError::WrongOwner,
            SourceError::Undecodable,
        ),
        (
            |body| {
                let mut value = account_value(&SWIG_PROGRAM_ID.to_base58(), &agent_account());
                value["data"][1] = json!("base58");
                chain(body, value)
            },
            RpcReadError::MalformedResponse,
            SourceError::Undecodable,
        ),
        (
            |body| {
                chain(
                    body,
                    account_value(&SWIG_PROGRAM_ID.to_base58(), &agent_account()[..40]),
                )
            },
            RpcReadError::Decode(SwigDecodeError::TruncatedHeader),
            SourceError::Undecodable,
        ),
        (
            |_| {
                (
                    200,
                    json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32016, "message": "Minimum context slot has not been reached"}}),
                )
            },
            RpcReadError::Rpc(-32016),
            SourceError::Unreachable,
        ),
        (
            |_| (503, json!({})),
            RpcReadError::HttpStatus(503),
            SourceError::Unreachable,
        ),
        (
            |_| (307, json!({})),
            RpcReadError::HttpStatus(307),
            SourceError::Unreachable,
        ),
        (
            |_| {
                (
                    200,
                    json!({"jsonrpc": "2.0", "id": 1, "result": {"value": null}}),
                )
            },
            RpcReadError::MalformedResponse,
            SourceError::Undecodable,
        ),
    ];
    for (reply, expected, mapped) in cases {
        let stub = stub(reply).await;
        let source = source(&stub);
        assert_eq!(source.read(ACCOUNT).await, Err(expected));
        assert_eq!(source.read_finalized(ACCOUNT).await, Err(mapped));
        let requests = stub.requests.lock().unwrap().clone();
        assert_eq!(requests[0]["method"], "getSlot", "{expected}");
        assert!(requests
            .iter()
            .filter(|request| request["method"] == "getAccountInfo")
            .all(|request| request["params"][1]["minContextSlot"] == FINALIZED_SLOT));
    }
}

#[tokio::test]
async fn unbound_accounts_and_unreachable_servers_never_yield_a_snapshot() {
    let stub = stub(active_agent).await;
    assert_eq!(
        source(&stub).read(Address([1; 32])).await,
        Err(RpcReadError::UnboundAccount)
    );
    assert!(stub.requests.lock().unwrap().is_empty());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    drop(listener);
    let source = RpcPolicySource::new(closed, HashMap::from([(ACCOUNT, AGENT)])).unwrap();
    assert_eq!(source.read(ACCOUNT).await, Err(RpcReadError::Transport));
    assert_eq!(source.finalized_slot().await, Err(SourceError::Unreachable));
}

#[test]
fn rpc_urls_naming_mainnet_or_without_http_are_refused() {
    for url in [
        "https://api.mainnet-beta.solana.com",
        "https://MAINNET.example-rpc.com/?key=x",
        "http://127.0.0.1:8899/mainnet",
    ] {
        assert_eq!(rpc_url(url), Err(RpcConfigError::MainnetUrl), "{url}");
    }
    for url in ["ftp://api.devnet.solana.com", "api.devnet.solana.com", ""] {
        assert_eq!(rpc_url(url), Err(RpcConfigError::InvalidUrl), "{url}");
    }
    assert_eq!(
        rpc_url("https://api.devnet.solana.com").unwrap().as_str(),
        "https://api.devnet.solana.com/"
    );
    assert!(rpc_url("http://127.0.0.1:8899").is_ok());
}

#[tokio::test]
async fn a_read_without_an_observed_slot_fetches_one_and_requires_it() {
    let stub = stub(active_agent).await;
    let snapshot = source(&stub).read(ACCOUNT).await.unwrap();
    assert_eq!(snapshot.slot, Slot(CONTEXT_SLOT));
    let requests = stub.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["method"], "getSlot");
    assert_eq!(requests[1]["params"][1]["minContextSlot"], FINALIZED_SLOT);
}

#[tokio::test]
async fn a_context_slot_below_the_requested_minimum_is_refused() {
    let behind = stub(|body| {
        let (status, mut reply) = active_agent(body);
        if body["method"] == "getAccountInfo" {
            reply["result"]["context"]["slot"] = (FINALIZED_SLOT - 1).into();
        }
        (status, reply)
    })
    .await;
    let source = source(&behind);
    assert_eq!(source.read(ACCOUNT).await, Err(RpcReadError::ContextBehind));
    assert_eq!(
        source.read_finalized(ACCOUNT).await,
        Err(SourceError::Unreachable)
    );

    let exact = stub(|body| {
        let (status, mut reply) = active_agent(body);
        if body["method"] == "getAccountInfo" {
            reply["result"]["context"]["slot"] = FINALIZED_SLOT.into();
        }
        (status, reply)
    })
    .await;
    assert_eq!(
        self::source(&exact).read(ACCOUNT).await.unwrap().slot,
        Slot(FINALIZED_SLOT)
    );
}

#[tokio::test]
async fn connect_proves_the_cluster_by_genesis_hash() {
    let devnet = stub(active_agent).await;
    let (_, cluster) = RpcPolicySource::connect(devnet.url.clone(), HashMap::new(), false)
        .await
        .unwrap();
    assert_eq!(cluster, Cluster::Devnet);
    assert_eq!(
        devnet.requests.lock().unwrap()[0],
        json!({"jsonrpc": "2.0", "id": 1, "method": "getGenesisHash", "params": []})
    );

    let cases: [(Reply, Result<Cluster, RpcConfigError>); 5] = [
        (
            |_| {
                (
                    200,
                    json!({"jsonrpc": "2.0", "id": 1, "result": MAINNET_GENESIS_HASH}),
                )
            },
            Err(RpcConfigError::MainnetCluster),
        ),
        (
            |_| {
                (
                    200,
                    json!({"jsonrpc": "2.0", "id": 1, "result": LOCAL_GENESIS_HASH}),
                )
            },
            Ok(Cluster::Localnet),
        ),
        (
            |_| (200, json!({"jsonrpc": "2.0", "id": 1, "result": 7})),
            Err(RpcConfigError::GenesisUnreadable),
        ),
        (
            |_| {
                (
                    200,
                    json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32601}}),
                )
            },
            Err(RpcConfigError::GenesisUnreadable),
        ),
        (|_| (503, json!({})), Err(RpcConfigError::GenesisUnreadable)),
    ];
    for (reply, expected) in cases {
        let stub = stub(reply).await;
        for allow_localnet in [false, true] {
            let connected =
                RpcPolicySource::connect(stub.url.clone(), HashMap::new(), allow_localnet)
                    .await
                    .map(|(_, cluster)| cluster);
            assert_eq!(connected, expected);
        }
    }
}

const LOCAL_GENESIS_HASH: &str = "4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY";

#[test]
fn only_devnet_or_an_allowed_local_validator_is_accepted() {
    assert_eq!(classify(DEVNET_GENESIS_HASH, false), Ok(Cluster::Devnet));
    assert_eq!(
        classify(MAINNET_GENESIS_HASH, true),
        Err(RpcConfigError::MainnetCluster)
    );
    assert_eq!(classify(LOCAL_GENESIS_HASH, true), Ok(Cluster::Localnet));
    assert_eq!(
        classify(LOCAL_GENESIS_HASH, false),
        Err(RpcConfigError::UnknownCluster)
    );
    for (url, loopback) in [
        ("http://127.0.0.1:8899", true),
        ("http://127.8.0.1:8899", true),
        ("http://[::1]:8899", true),
        ("http://LocalHost:8899", true),
        ("https://api.devnet.solana.com", false),
        ("http://validator:8899", false),
        ("http://localhost.example.com:8899", false),
        ("http://10.0.0.1:8899", false),
    ] {
        assert_eq!(is_loopback(&Url::parse(url).unwrap()), loopback, "{url}");
    }
}
