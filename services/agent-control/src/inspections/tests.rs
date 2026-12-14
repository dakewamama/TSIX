use std::{
    io::{Read as _, Write},
    net::SocketAddr,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx_core::{migrate::Migrator, query::query};
use sqlx_postgres::PgPoolOptions;
use tokio::{net::TcpListener, task::JoinHandle};

use super::*;
use crate::{
    budget::parse_bindings,
    inspection::{
        associated_token_account,
        tests::{legacy_transaction, sign, swig_wallet, transfer_checked},
        Message, SWIG_PROGRAM, TOKEN_PROGRAM,
    },
    policy_mirror::{
        rpc::tests::{
            account_value, active_agent, chain, stub, Reply, Stub, CONTEXT_SLOT, FINALIZED_SLOT,
        },
        swig_account::tests::{swig_account, DEVNET_USDC},
        AccountSnapshot, Commitment, MintBudget as MirrorMint, PolicyRecord, PolicyState,
        RpcPolicySource, Slot,
    },
    swig::{decode_sign_v2, Actions, SWIG_PROGRAM_ID},
};

const PAYER: Address = Address([0x11; 32]);
const SOURCE: Address = Address([0x12; 32]);
const DESTINATION: Address = Address([0x13; 32]);
const OTHER_PROGRAM: Address = Address([0x14; 32]);
const OTHER_MINT: Address = Address([0x15; 32]);
const TOKEN_OWNER: Address = Address([0x16; 32]);
/// The simulation stub fails a transfer of this amount at instruction 0 with Swig's custom error
/// 3011, as the program does above the role's token limit.
const REFUSED_AMOUNT: u64 = 3_011;
/// The simulation stub credits one base unit less than this amount, as a transfer fee would.
const SHORT_CREDIT_AMOUNT: u64 = 1_234;
const RENT: u64 = 2_039_280;
const BINDING: &str = "worker=75hbt6uvDqjPZ9WgFtMhBnTeyHw7cinoHiz4FD2vEz2d#1@29d2S7vB453rNYFdR5Ycwt7y9haRT5fwVwL9zTmBhfV2";

fn base58(address: Address) -> String {
    bs58::encode(address.0).into_string()
}

fn usdc() -> Address {
    Address(decode_base58(DEVNET_USDC).unwrap())
}

/// A legacy transaction holding one six-decimal `TransferChecked` from `SOURCE` to `DESTINATION`
/// authorized by `PAYER`, followed by an instruction for `extra` when given.
fn transaction(mint: Address, amount: u64, extra: Option<Address>) -> String {
    let mut keys = vec![PAYER, SOURCE, DESTINATION, mint, TOKEN_PROGRAM];
    keys.extend(extra);
    let mut transfer = vec![12];
    transfer.extend(amount.to_le_bytes());
    transfer.push(6);
    let mut instructions = vec![(4u8, vec![1u8, 3, 2, 0], transfer)];
    if extra.is_some() {
        instructions.push((5, Vec::new(), vec![1]));
    }
    let count = |n: usize| u8::try_from(n).unwrap();
    let mut wire = vec![1];
    wire.extend([0; 64]);
    wire.extend([1, 0, count(keys.len() - 3), count(keys.len())]);
    for key in &keys {
        wire.extend(key.0);
    }
    wire.extend([9; 32]);
    wire.push(count(instructions.len()));
    for (program, accounts, data) in instructions {
        wire.extend([program, count(accounts.len())]);
        wire.extend(accounts);
        wire.push(count(data.len()));
        wire.extend(data);
    }
    STANDARD.encode(wire)
}

fn request(transaction: &str, mint: Address, amount: &str) -> String {
    json!({
        "transaction": transaction,
        "intent": {
            "payer": base58(PAYER),
            "source_token_account": base58(SOURCE),
            "destination_token_account": base58(DESTINATION),
            "mint": base58(mint),
            "amount": amount,
            "decimals": 6,
        },
    })
    .to_string()
}

fn allowed(org: &str) -> Value {
    json!({
        "organization_id": org,
        "agent_id": "worker",
        "verdict": "allow",
        "reasons": [],
        "as_of_slot": "412000017",
    })
}

fn denied(org: &str, reason: Value) -> Value {
    json!({
        "organization_id": org,
        "agent_id": "worker",
        "verdict": "deny",
        "reasons": [reason],
        "as_of_slot": "412000017",
    })
}

/// The mint and amount of the transaction's transfer, direct or wrapped in a Swig `SignV2`.
fn transfer_of(message: &Message) -> (Address, u64) {
    let key = |index: &u8| message.account_keys[usize::from(*index)];
    for instruction in &message.instructions {
        let program = key(&instruction.program_id_index);
        let (accounts, data) = if program == SWIG_PROGRAM {
            let sign = decode_sign_v2(&instruction.data).unwrap();
            let outer: Vec<Address> = instruction.accounts.iter().map(key).collect();
            let inner = &sign.instructions[0];
            let accounts: Vec<Address> = inner
                .accounts
                .iter()
                .map(|index| outer[usize::from(*index)])
                .collect();
            (accounts, inner.data.clone())
        } else if program == TOKEN_PROGRAM {
            (
                instruction.accounts.iter().map(key).collect(),
                instruction.data.clone(),
            )
        } else {
            continue;
        };
        return (
            accounts[1],
            u64::from_le_bytes(data[1..9].try_into().unwrap()),
        );
    }
    panic!("the transaction holds no transfer");
}

fn token_account(mint: Address, amount: u64) -> Value {
    let mut data = vec![0u8; 165];
    data[0..32].copy_from_slice(&mint.0);
    data[32..64].copy_from_slice(&TOKEN_OWNER.0);
    data[64..72].copy_from_slice(&amount.to_le_bytes());
    data[108] = 1;
    let mut account = account_value(&base58(TOKEN_PROGRAM), &data);
    account["lamports"] = RENT.into();
    account
}

fn token_balance(index: usize, mint: Address, amount: u64) -> Value {
    json!({
        "accountIndex": index,
        "mint": base58(mint),
        "owner": base58(TOKEN_OWNER),
        "programId": base58(TOKEN_PROGRAM),
        "uiTokenAmount": {"amount": amount.to_string(), "decimals": 6, "uiAmountString": "0"},
    })
}

/// A `simulateTransaction` result that runs the transaction's transfer: the requested source
/// holds 10 tokens and loses the amount, the requested destination holds 1 token and gains it.
fn simulation_value(body: &Value) -> Value {
    let wire = STANDARD
        .decode(body["params"][0].as_str().unwrap())
        .unwrap();
    let message = decode_transaction(&wire).unwrap().message;
    let (mint, amount) = transfer_of(&message);
    if amount == REFUSED_AMOUNT {
        return json!({
            "err": {"InstructionError": [0, {"Custom": 3011}]},
            "logs": ["Program log: token limit exceeded"],
            "accounts": [null, null],
        });
    }
    let credit = if amount == SHORT_CREDIT_AMOUNT {
        amount - 1
    } else {
        amount
    };
    let index = |n: usize| {
        let address = Address(
            decode_base58(
                body["params"][1]["accounts"]["addresses"][n]
                    .as_str()
                    .unwrap(),
            )
            .unwrap(),
        );
        message
            .account_keys
            .iter()
            .position(|key| *key == address)
            .unwrap()
    };
    let (source_before, destination_before) = (10_000_000u64, 1_000_000u64);
    let lamports = vec![RENT; message.account_keys.len()];
    json!({
        "err": null,
        "logs": [],
        "accounts": [
            token_account(mint, source_before - amount),
            token_account(mint, destination_before + credit),
        ],
        "preBalances": lamports,
        "postBalances": lamports,
        "preTokenBalances": [
            token_balance(index(0), mint, source_before),
            token_balance(index(1), mint, destination_before),
        ],
        "postTokenBalances": [
            token_balance(index(0), mint, source_before - amount),
            token_balance(index(1), mint, destination_before + credit),
        ],
        "unitsConsumed": 21_000,
    })
}

/// The bound agent's chain as `active_agent` serves it, plus `simulateTransaction`.
fn simulated(body: &Value) -> (u16, Value) {
    if body["method"] != "simulateTransaction" {
        return active_agent(body);
    }
    let result = json!({"context": {"apiVersion": "3.1.14", "slot": CONTEXT_SLOT}, "value": simulation_value(body)});
    (200, json!({"jsonrpc": "2.0", "id": 1, "result": result}))
}

async fn exchange(addr: SocketAddr, request: String) -> (u16, String) {
    let response = tokio::task::spawn_blocking(move || {
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    })
    .await
    .unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, body.to_owned())
}

/// Agent Control on a loopback port with one registered agent whose Swig binding is read
/// through the policy mirror from an RPC stub answering with `reply`.
struct Harness {
    addr: SocketAddr,
    org: String,
    key: SigningKey,
    stub: Stub,
    nonces: AtomicUsize,
    server: JoinHandle<()>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn harness(name: &str, reply: Reply) -> Harness {
    let url = std::env::var("AGENT_CONTROL_TEST_DATABASE_URL").unwrap();
    let db = PgPoolOptions::new().connect(&url).await.unwrap();
    Migrator::new(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/migrations"
    )))
    .await
    .unwrap()
    .run(&db)
    .await
    .unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let org = format!("inspect-{name}-{}", now.as_nanos());
    let key = SigningKey::from_bytes(&[51; 32]);
    query("INSERT INTO agent_control.organizations (id) VALUES ($1)")
        .bind(&org)
        .execute(&db)
        .await
        .unwrap();
    query("INSERT INTO agent_control.agents (organization_id, id, wallet, request_key) VALUES ($1, 'worker', $2, $3)")
        .bind(&org)
        .bind(PAYER.0.as_slice())
        .bind(key.verifying_key().to_bytes().as_slice())
        .execute(&db)
        .await
        .unwrap();
    let stub = stub(reply).await;
    let bindings = parse_bindings(&format!("{org}/{BINDING}")).unwrap();
    let roles = bindings.iter().map(|b| (b.account, b.role)).collect();
    let source = RpcPolicySource::new(stub.url.clone(), roles).unwrap();
    let app: Router = routes(db, MirrorBudget::new(source, &bindings, 150).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    Harness {
        addr,
        org,
        key,
        stub,
        nonces: AtomicUsize::new(0),
        server,
    }
}

impl Harness {
    async fn post(&self, body: &str, signed: bool) -> (u16, String) {
        let path = format!("/v1/organizations/{}/agents/worker/inspections", self.org);
        let mut headers = String::new();
        if signed {
            let seconds = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let nonce = format!("inspect_{:016}", self.nonces.fetch_add(1, Ordering::SeqCst));
            let hash = Sha256::digest(body.as_bytes());
            let canonical =
                format!("tsix-agent-request-v1\nPOST\n{path}\n{hash:x}\n{seconds}\n{nonce}");
            let signature =
                bs58::encode(self.key.sign(canonical.as_bytes()).to_bytes()).into_string();
            headers = format!("X-TSIX-Timestamp: {seconds}\r\nX-TSIX-Nonce: {nonce}\r\nX-TSIX-Signature: {signature}\r\n");
        }
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            self.addr,
            body.len()
        );
        exchange(self.addr, request).await
    }

    async fn inspect(&self, body: &str) -> Value {
        let (status, response) = self.post(body, true).await;
        assert_eq!(status, 200, "{response}");
        serde_json::from_str(&response).unwrap()
    }

    fn account_reads(&self) -> usize {
        self.stub
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request["method"] == "getAccountInfo")
            .count()
    }

    fn simulations(&self) -> Vec<Value> {
        self.stub
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request["method"] == "simulateTransaction")
            .cloned()
            .collect()
    }
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn a_bare_transfer_by_a_swig_bound_agent_is_denied() {
    let h = harness("bare", simulated).await;
    let bare = request(&transaction(usdc(), 2_500_000, None), usdc(), "2500000");
    assert_eq!(
        h.inspect(&bare).await,
        denied(&h.org, json!({"code": "swig_required"}))
    );
}

/// A Swig `SignV2` for the bound account, signed by `authority` as fee payer for `role_id`, that
/// wraps `inner` or else one six-decimal `TransferChecked` of `amount` of `mint` from the Swig
/// wallet's token account to `DESTINATION`, followed by `extra` when given.
fn swig_transaction_of(
    mint: Address,
    authority: Address,
    role_id: u32,
    amount: u64,
    inner: Option<crate::swig::Instruction>,
    extra: Option<crate::swig::Instruction>,
) -> String {
    let binding = &parse_bindings(&format!("acme/{BINDING}")).unwrap()[0];
    let wallet = swig_wallet(binding.account);
    let source = associated_token_account(wallet, TOKEN_PROGRAM, mint).unwrap();
    let inner = inner.unwrap_or_else(|| {
        transfer_checked(TOKEN_PROGRAM, source, mint, DESTINATION, wallet, amount)
    });
    let mut instructions = vec![sign(binding.account, wallet, authority, role_id, &[inner])];
    instructions.extend(extra);
    STANDARD.encode(legacy_transaction(authority, &instructions))
}

fn swig_transaction(
    authority: Address,
    role_id: u32,
    amount: u64,
    inner: Option<crate::swig::Instruction>,
) -> String {
    swig_transaction_of(usdc(), authority, role_id, amount, inner, None)
}

/// The bound role authority and the Swig wallet's token account for `mint`.
fn swig_payer_and_source_of(mint: Address) -> (Address, Address) {
    let binding = &parse_bindings(&format!("acme/{BINDING}")).unwrap()[0];
    let wallet = swig_wallet(binding.account);
    let source = associated_token_account(wallet, TOKEN_PROGRAM, mint).unwrap();
    (binding.role.authority, source)
}

fn swig_payer_and_source() -> (Address, Address) {
    swig_payer_and_source_of(usdc())
}

fn swig_request_of(transaction: &str, mint: Address, source: Address, amount: &str) -> String {
    let (payer, _) = swig_payer_and_source_of(mint);
    json!({
        "transaction": transaction,
        "intent": {
            "payer": base58(payer),
            "source_token_account": base58(source),
            "destination_token_account": base58(DESTINATION),
            "mint": base58(mint),
            "amount": amount,
            "decimals": 6,
        },
    })
    .to_string()
}

fn swig_request(transaction: &str, source: Address, amount: &str) -> String {
    swig_request_of(transaction, usdc(), source, amount)
}

fn other_program() -> crate::swig::Instruction {
    crate::swig::Instruction {
        program_id: crate::swig::Pubkey::from_bytes(OTHER_PROGRAM.0),
        accounts: Vec::new(),
        data: vec![1],
    }
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn a_swig_wrapped_payment_for_the_bound_role_is_allowed() {
    let h = harness("swig", simulated).await;
    let (authority, source) = swig_payer_and_source();
    let exact = swig_transaction(authority, 1, 2_500_000, None);
    assert_eq!(
        h.inspect(&swig_request(&exact, source, "2500000")).await,
        allowed(&h.org)
    );
    let other_role = swig_transaction(authority, 2, 2_500_000, None);
    assert_eq!(
        h.inspect(&swig_request(&other_role, source, "2500000"))
            .await,
        denied(&h.org, json!({"code": "swig_role_mismatch"}))
    );
    assert_eq!(
        h.inspect(&swig_request(&exact, SOURCE, "2500000")).await,
        denied(
            &h.org,
            json!({"code": "intent_source_not_swig_token_account"})
        )
    );
    let over_limit = swig_transaction(authority, 1, 5_000_001, None);
    assert_eq!(
        h.inspect(&swig_request(&over_limit, source, "5000001"))
            .await,
        denied(&h.org, json!({"code": "amount_above_limit"}))
    );
    let unknown_inner = swig_transaction(authority, 1, 2_500_000, Some(other_program()));
    assert_eq!(
        h.inspect(&swig_request(&unknown_inner, source, "2500000"))
            .await,
        denied(
            &h.org,
            json!({"code": "unknown_inner_program", "instruction": 0, "program": base58(OTHER_PROGRAM)})
        )
    );
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn an_allowed_swig_payment_also_requires_a_successful_simulation() {
    let h = harness("simulate", simulated).await;
    let (authority, source) = swig_payer_and_source();
    let exact = swig_transaction(authority, 1, 2_500_000, None);
    assert_eq!(
        h.inspect(&swig_request(&exact, source, "2500000")).await,
        allowed(&h.org)
    );
    assert_eq!(
        h.simulations(),
        vec![json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "simulateTransaction",
            "params": [
                exact,
                {
                    "commitment": "finalized",
                    "encoding": "base64",
                    "sigVerify": false,
                    "replaceRecentBlockhash": true,
                    "minContextSlot": FINALIZED_SLOT,
                    "accounts": {
                        "encoding": "base64",
                        "addresses": [base58(source), base58(DESTINATION)],
                    },
                }
            ]
        })]
    );

    let other_role = swig_transaction(authority, 2, 2_500_000, None);
    assert_eq!(
        h.inspect(&swig_request(&other_role, source, "2500000"))
            .await,
        denied(&h.org, json!({"code": "swig_role_mismatch"}))
    );
    assert_eq!(h.simulations().len(), 1);

    let refused = swig_transaction(authority, 1, REFUSED_AMOUNT, None);
    assert_eq!(
        h.inspect(&swig_request(&refused, source, &REFUSED_AMOUNT.to_string()))
            .await,
        denied(
            &h.org,
            json!({"code": "simulation_failed", "instruction": 0, "simulation_error": "custom_3011"})
        )
    );
    assert_eq!(h.simulations().len(), 2);
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn a_simulated_credit_below_the_declared_amount_is_denied() {
    let h = harness("credit", simulated).await;
    let (authority, source) = swig_payer_and_source();
    let full = SHORT_CREDIT_AMOUNT + 1;
    assert_eq!(
        h.inspect(&swig_request(
            &swig_transaction(authority, 1, full, None),
            source,
            &full.to_string()
        ))
        .await,
        allowed(&h.org)
    );
    assert_eq!(
        h.inspect(&swig_request(
            &swig_transaction(authority, 1, SHORT_CREDIT_AMOUNT, None),
            source,
            &SHORT_CREDIT_AMOUNT.to_string()
        ))
        .await,
        denied(&h.org, json!({"code": "destination_delta_mismatch"}))
    );
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn a_failing_simulation_rpc_is_service_unavailable() {
    let replies: [Reply; 3] = [
        |body| match body["method"].as_str() {
            Some("simulateTransaction") => (503, json!({})),
            _ => active_agent(body),
        },
        |body| match body["method"].as_str() {
            Some("simulateTransaction") => (
                200,
                json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32602, "message": "invalid"}}),
            ),
            _ => active_agent(body),
        },
        |body| {
            let (status, mut reply) = simulated(body);
            if body["method"] == "simulateTransaction" {
                reply["result"]["value"]
                    .as_object_mut()
                    .unwrap()
                    .remove("preTokenBalances");
            }
            (status, reply)
        },
    ];
    for (n, reply) in replies.into_iter().enumerate() {
        let h = harness(&format!("simdown{n}"), reply).await;
        let (authority, source) = swig_payer_and_source();
        let other_role = swig_transaction(authority, 2, 2_500_000, None);
        assert_eq!(
            h.inspect(&swig_request(&other_role, source, "2500000"))
                .await,
            denied(&h.org, json!({"code": "swig_role_mismatch"}))
        );
        let exact = swig_request(
            &swig_transaction(authority, 1, 2_500_000, None),
            source,
            "2500000",
        );
        assert_eq!(h.post(&exact, true).await, (503, String::new()), "{n}");
        assert_eq!(h.simulations().len(), 1, "{n}");
    }
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn an_instruction_for_an_unknown_program_is_denied() {
    let h = harness("unknown", simulated).await;
    let (authority, source) = swig_payer_and_source();
    let plain = swig_transaction(authority, 1, 2_500_000, None);
    assert_eq!(
        h.inspect(&swig_request(&plain, source, "2500000")).await,
        allowed(&h.org)
    );
    let with_extra =
        swig_transaction_of(usdc(), authority, 1, 2_500_000, None, Some(other_program()));
    let extra = swig_request(&with_extra, source, "2500000");
    assert_eq!(
        h.inspect(&extra).await,
        denied(
            &h.org,
            json!({"code": "unknown_program", "instruction": 1, "program": base58(OTHER_PROGRAM)})
        )
    );
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn an_amount_that_differs_from_the_declared_payment_is_denied() {
    let h = harness("amount", simulated).await;
    let (authority, source) = swig_payer_and_source();
    let wire = swig_transaction(authority, 1, 2_500_000, None);
    assert_eq!(
        h.inspect(&swig_request(&wire, source, "2500000")).await,
        allowed(&h.org)
    );
    assert_eq!(
        h.inspect(&swig_request(&wire, source, "2500001")).await,
        denied(&h.org, json!({"code": "amount_mismatch"}))
    );
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn a_mint_outside_the_policy_is_denied() {
    let h = harness("mint", simulated).await;
    let (authority, source) = swig_payer_and_source();
    assert_eq!(
        h.inspect(&swig_request(
            &swig_transaction(authority, 1, 1_000, None),
            source,
            "1000"
        ))
        .await,
        allowed(&h.org)
    );
    let (_, other_source) = swig_payer_and_source_of(OTHER_MINT);
    let other = swig_request_of(
        &swig_transaction_of(OTHER_MINT, authority, 1, 1_000, None, None),
        OTHER_MINT,
        other_source,
        "1000",
    );
    assert_eq!(
        h.inspect(&other).await,
        denied(&h.org, json!({"code": "mint_not_allowed"}))
    );
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn a_revoked_role_denies_every_transaction() {
    let h = harness("revoked", |body| {
        let data = swig_account(2, &[(1, &[0x22; 32], 0, Actions::new().all())]);
        chain(body, account_value(&SWIG_PROGRAM_ID.to_base58(), &data))
    })
    .await;
    let exact = request(&transaction(usdc(), 2_500_000, None), usdc(), "2500000");
    assert_eq!(
        h.inspect(&exact).await,
        denied(&h.org, json!({"code": "policy_revoked"}))
    );
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn unsigned_or_replayed_requests_are_unauthorized_before_any_policy_read() {
    let h = harness("unsigned", simulated).await;
    let (authority, source) = swig_payer_and_source();
    let exact = swig_request(
        &swig_transaction(authority, 1, 2_500_000, None),
        source,
        "2500000",
    );
    assert_eq!(h.post(&exact, false).await, (401, String::new()));
    assert_eq!(h.account_reads(), 0);
    assert_eq!(h.inspect(&exact).await, allowed(&h.org));
    h.nonces.fetch_sub(1, Ordering::SeqCst);
    assert_eq!(h.post(&exact, true).await, (401, String::new()));
    assert_eq!(h.account_reads(), 1);
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn malformed_transactions_and_intents_are_bad_requests() {
    let h = harness("malformed", simulated).await;
    let wire = transaction(usdc(), 2_500_000, None);
    let mut truncated = STANDARD.decode(&wire).unwrap();
    truncated.pop();
    let mut extra_field: Value = serde_json::from_str(&request(&wire, usdc(), "2500000")).unwrap();
    extra_field["intent"]["memo"] = "x".into();
    for body in [
        request(&STANDARD.encode(truncated), usdc(), "2500000"),
        request("not base64!", usdc(), "2500000"),
        request(&wire, usdc(), "02500000"),
        request(&wire, usdc(), "18446744073709551616"),
        request(&wire, Address([0; 32]), "2500000").replace(&base58(Address([0; 32])), "abc"),
        extra_field.to_string(),
        "{".into(),
    ] {
        assert_eq!(h.post(&body, true).await, (400, String::new()), "{body}");
    }
    assert_eq!(h.account_reads(), 0);
    let (authority, source) = swig_payer_and_source();
    let swig = swig_transaction(authority, 1, 2_500_000, None);
    assert_eq!(
        h.inspect(&swig_request(&swig, source, "2500000")).await,
        allowed(&h.org)
    );
}

#[tokio::test]
#[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
async fn an_unreachable_policy_source_is_service_unavailable() {
    let h = harness("down", |_| (503, Value::Null)).await;
    let exact = request(&transaction(usdc(), 2_500_000, None), usdc(), "2500000");
    assert_eq!(h.post(&exact, false).await, (401, String::new()));
    assert_eq!(h.post(&exact, true).await, (503, String::new()));
}

#[tokio::test]
async fn unauthenticated_requests_never_reach_the_policy_source() {
    let db = PgPoolOptions::new()
        .connect_lazy("postgres://127.0.0.1/agents")
        .unwrap();
    let stub = stub(active_agent).await;
    let bindings = parse_bindings(&format!("acme/{BINDING}")).unwrap();
    let roles = bindings.iter().map(|b| (b.account, b.role)).collect();
    let source = RpcPolicySource::new(stub.url.clone(), roles).unwrap();
    let app: Router = routes(db, MirrorBudget::new(source, &bindings, 150).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
    let body = request(&transaction(usdc(), 2_500_000, None), usdc(), "2500000");
    for (path, headers) in [
        ("/v1/organizations/acme/agents/worker/inspections", ""),
        ("/v1/organizations/ACME/agents/worker/inspections", ""),
        (
            "/v1/organizations/acme/agents/worker/inspections",
            "X-TSIX-Timestamp: 0\r\nX-TSIX-Nonce: local_request_01\r\nX-TSIX-Signature: 1\r\n",
        ),
    ] {
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            body.len()
        );
        assert_eq!(
            exchange(addr, request).await,
            (401, String::new()),
            "{path}"
        );
    }
    server.abort();
    assert!(stub.requests.lock().unwrap().is_empty());
}

fn active_policy(mint: Address, per_payment_limit: u64) -> PolicyState {
    PolicyState::Active(PolicyRecord {
        mints: vec![MirrorMint {
            mint,
            per_payment_limit,
            available: per_payment_limit,
            committed: 0,
            settled: 0,
            window_slots: None,
        }],
        max_priority_fee_lamports: 0,
    })
}

fn policy_read(account: u8, slot: u64, state: PolicyState) -> Read {
    Read::Rpc {
        snapshot: AccountSnapshot {
            account: Address([account; 32]),
            slot: Slot(slot),
            commitment: Commitment::Finalized,
            state,
        },
        watermark: Slot(slot),
        divergent: false,
    }
}

#[test]
fn ac09_a_child_is_refused_above_its_parent_in_inspection() {
    let mint = usdc();
    let binding = SwigBinding {
        account: Address([0x5a; 32]),
        role_id: 1,
        authority: PAYER,
    };
    let child = policy_read(0x5a, 20, active_policy(mint, 5_000_000));
    let parent = policy_read(0x6b, 19, active_policy(mint, 3_000_000));
    let AgentPolicy::Active(policy) = policy_from_chain(&[child, parent], binding).unwrap().policy
    else {
        panic!("expected an active policy");
    };
    let intent = |amount| PaymentIntent {
        payer: PAYER,
        source_token_account: SOURCE,
        destination_token_account: DESTINATION,
        mint,
        amount,
        decimals: 6,
    };
    let above = STANDARD.decode(transaction(mint, 4_000_000, None)).unwrap();
    assert_eq!(
        inspect(&above, &intent(4_000_000), &policy, None),
        Verdict::Deny(DenyReason::AmountAboveLimit)
    );
    let within = STANDARD.decode(transaction(mint, 2_500_000, None)).unwrap();
    assert!(matches!(
        inspect(&within, &intent(2_500_000), &policy, None),
        Verdict::Allow(_)
    ));
}

#[test]
fn ac09_a_revoked_ancestor_revokes_the_child() {
    let mint = usdc();
    let binding = SwigBinding {
        account: Address([0x5a; 32]),
        role_id: 1,
        authority: PAYER,
    };
    let child = policy_read(0x5a, 20, active_policy(mint, 5_000_000));
    let parent = policy_read(0x6b, 19, PolicyState::Revoked);
    let policy = policy_from_chain(&[child, parent], binding).unwrap();
    assert!(matches!(policy.policy, AgentPolicy::Revoked));
}

#[test]
fn ac09_a_mint_outside_the_parent_is_not_allowed() {
    let binding = SwigBinding {
        account: Address([0x5a; 32]),
        role_id: 1,
        authority: PAYER,
    };
    let child = policy_read(0x5a, 20, active_policy(usdc(), 5_000_000));
    let parent = policy_read(0x6b, 19, active_policy(OTHER_MINT, 5_000_000));
    let AgentPolicy::Active(policy) = policy_from_chain(&[child, parent], binding).unwrap().policy
    else {
        panic!("expected an active policy");
    };
    assert!(policy.mints.is_empty());
}
