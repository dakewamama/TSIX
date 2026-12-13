use serde_json::json;

use super::*;
use crate::{
    inspection::{decode_transaction, tests::legacy_transaction},
    policy_mirror::rpc::{
        tests::{stub, CONTEXT_SLOT, FINALIZED_SLOT},
        RpcReadError,
    },
};

const MINT: Address = Address([0x21; 32]);
const SOURCE: Address = Address([0x22; 32]);
const DESTINATION: Address = Address([0x23; 32]);
const SOURCE_OWNER: Address = Address([0x24; 32]);
const DESTINATION_OWNER: Address = Address([0x25; 32]);
const AUTHORITY: Address = Address([0x26; 32]);
const OTHER: Address = Address([0x27; 32]);
const SYSTEM_PROGRAM: Address = Address([0; 32]);

const AMOUNT: u64 = 2_500_000;
const SOURCE_BEFORE: u64 = 10_000_000;
const DESTINATION_BEFORE: u64 = 1_000_000;
const RENT: u64 = 2_039_280;

fn base58(address: Address) -> String {
    bs58::encode(address.0).into_string()
}

fn expected(token_program: Address) -> Expected {
    Expected {
        transfer: TokenTransfer {
            token_program,
            source: SOURCE,
            mint: MINT,
            destination: DESTINATION,
            authority: AUTHORITY,
            amount: AMOUNT,
            decimals: 6,
        },
        source_index: 1,
        destination_index: 2,
    }
}

/// SPL Token account bytes: mint, owner, amount, no delegate, `state`, not native, no close
/// authority.
fn token_data(mint: Address, owner: Address, amount: u64, state: u8) -> Vec<u8> {
    let mut data = vec![0u8; 165];
    data[0..32].copy_from_slice(&mint.0);
    data[32..64].copy_from_slice(&owner.0);
    data[64..72].copy_from_slice(&amount.to_le_bytes());
    data[108] = state;
    data
}

/// Token-2022 account bytes with the account type byte and a `TransferFeeAmount` extension
/// (type 2, length 8) holding `withheld`.
fn token_2022_data(mint: Address, owner: Address, amount: u64, withheld: u64) -> Vec<u8> {
    let mut data = token_data(mint, owner, amount, 1);
    data.push(2);
    data.extend(2u16.to_le_bytes());
    data.extend(8u16.to_le_bytes());
    data.extend(withheld.to_le_bytes());
    data
}

fn post(program: Address, lamports: u64, data: &[u8]) -> Value {
    json!({
        "data": [STANDARD.encode(data), "base64"],
        "executable": false,
        "lamports": lamports,
        "owner": base58(program),
        "rentEpoch": 18_446_744_073_709_551_615u64,
        "space": data.len(),
    })
}

fn pre_token(index: usize, mint: Address, owner: Address, program: Address, amount: &str) -> Value {
    json!({
        "accountIndex": index,
        "mint": base58(mint),
        "owner": base58(owner),
        "programId": base58(program),
        "uiTokenAmount": {"amount": amount, "decimals": 6, "uiAmountString": "0"},
    })
}

/// A successful simulation of `AMOUNT` from `SOURCE` (key 1) to `DESTINATION` (key 2) under
/// `program`, crediting `credit` to the destination.
fn simulated(program: Address, credit: u64) -> Value {
    let data = |owner, amount| {
        if program == TOKEN_2022_PROGRAM {
            token_2022_data(MINT, owner, amount, AMOUNT - credit)
        } else {
            token_data(MINT, owner, amount, 1)
        }
    };
    json!({
        "err": null,
        "logs": ["Program log: Instruction: TransferChecked"],
        "accounts": [
            post(program, RENT, &data(SOURCE_OWNER, SOURCE_BEFORE - AMOUNT)),
            post(program, RENT, &data(DESTINATION_OWNER, DESTINATION_BEFORE + credit)),
        ],
        "unitsConsumed": 6_200,
        "fee": 5_000,
        "preBalances": [1_000_000_000u64, RENT, RENT, 1_461_600, 1],
        "postBalances": [999_995_000u64, RENT, RENT, 1_461_600, 1],
        "preTokenBalances": [
            pre_token(1, MINT, SOURCE_OWNER, program, "10000000"),
            pre_token(2, MINT, DESTINATION_OWNER, program, "1000000"),
        ],
        "postTokenBalances": [
            pre_token(1, MINT, SOURCE_OWNER, program, "7500000"),
            pre_token(2, MINT, DESTINATION_OWNER, program, &(DESTINATION_BEFORE + credit).to_string()),
        ],
        "replacementBlockhash": {"blockhash": "11111111111111111111111111111111", "lastValidBlockHeight": 1},
    })
}

fn success() -> Value {
    simulated(TOKEN_PROGRAM, AMOUNT)
}

fn deny(denial: SimulationDenial) -> Result<(), Rejection> {
    Err(Rejection::Deny(denial))
}

#[test]
fn exact_deltas_on_unchanged_accounts_pass() {
    assert_eq!(check(&success(), &expected(TOKEN_PROGRAM)), Ok(()));
}

#[test]
fn a_failed_simulation_denies_with_the_instruction_and_error_name_only() {
    let cases = [
        (
            json!({"InstructionError": [0, {"Custom": 3011}]}),
            Some(0),
            "custom_3011",
        ),
        (
            json!({"InstructionError": [1, "InvalidAccountData"]}),
            Some(1),
            "invalid_account_data",
        ),
        (
            json!({"InstructionError": [0, {"BorshIoError": "raw text from the program"}]}),
            Some(0),
            "borsh_io_error",
        ),
        (
            json!("InsufficientFundsForFee"),
            None,
            "insufficient_funds_for_fee",
        ),
        (
            json!({"InsufficientFundsForRent": {"account_index": 2}}),
            None,
            "insufficient_funds_for_rent",
        ),
        (json!("not a variant name"), None, "unknown"),
        (
            json!({"InstructionError": [0, "lower"]}),
            Some(0),
            "unknown",
        ),
        (json!(7), None, "unknown"),
    ];
    for (err, instruction, error) in cases {
        let mut value = success();
        value["err"] = err.clone();
        value["logs"] = json!(["Program log: secret detail", "Program failed"]);
        value["accounts"] = json!([null, null]);
        assert_eq!(
            check(&value, &expected(TOKEN_PROGRAM)),
            deny(SimulationDenial::Failed {
                instruction,
                error: error.into()
            }),
            "{err}"
        );
    }
}

#[test]
fn wrong_balance_deltas_deny() {
    let expected = expected(TOKEN_PROGRAM);
    let mut value = success();
    value["accounts"][0] = post(
        TOKEN_PROGRAM,
        RENT,
        &token_data(MINT, SOURCE_OWNER, SOURCE_BEFORE - AMOUNT + 1, 1),
    );
    assert_eq!(
        check(&value, &expected),
        deny(SimulationDenial::SourceDeltaMismatch)
    );
    let mut value = success();
    value["accounts"][0] = post(
        TOKEN_PROGRAM,
        RENT,
        &token_data(MINT, SOURCE_OWNER, SOURCE_BEFORE - AMOUNT - 1, 1),
    );
    assert_eq!(
        check(&value, &expected),
        deny(SimulationDenial::SourceDeltaMismatch)
    );
    for credit in [AMOUNT - 1, AMOUNT + 1, 0] {
        assert_eq!(
            check(&simulated(TOKEN_PROGRAM, credit), &expected),
            deny(SimulationDenial::DestinationDeltaMismatch),
            "{credit}"
        );
    }
    let mut overdrawn = success();
    overdrawn["preTokenBalances"][0]["uiTokenAmount"]["amount"] = json!("2499999");
    assert_eq!(
        check(&overdrawn, &expected),
        deny(SimulationDenial::SourceDeltaMismatch)
    );
}

#[test]
fn a_missing_account_denies() {
    let expected = expected(TOKEN_PROGRAM);
    for index in 0..2 {
        let mut value = success();
        value["accounts"][index] = Value::Null;
        assert_eq!(
            check(&value, &expected),
            deny(SimulationDenial::AccountMissing),
            "post {index}"
        );
        let mut value = success();
        value["preTokenBalances"]
            .as_array_mut()
            .unwrap()
            .remove(index);
        assert_eq!(
            check(&value, &expected),
            deny(SimulationDenial::AccountMissing),
            "pre {index}"
        );
    }
}

#[test]
fn undecodable_account_data_denies() {
    let expected = expected(TOKEN_PROGRAM);
    let valid = token_data(MINT, DESTINATION_OWNER, DESTINATION_BEFORE + AMOUNT, 1);
    let mut cases = vec![
        json!({"data": ["!!!", "base64"], "lamports": RENT, "owner": base58(TOKEN_PROGRAM)}),
        json!({"data": [STANDARD.encode(&valid), "base58"], "lamports": RENT, "owner": base58(TOKEN_PROGRAM)}),
        json!({"data": STANDARD.encode(&valid), "lamports": RENT, "owner": base58(TOKEN_PROGRAM)}),
        json!({"data": [STANDARD.encode(&valid), "base64"], "owner": base58(TOKEN_PROGRAM)}),
        json!({"data": [STANDARD.encode(&valid), "base64"], "lamports": RENT, "owner": "not base58"}),
        post(TOKEN_PROGRAM, RENT, &valid[..164]),
        post(SYSTEM_PROGRAM, RENT, &valid),
        post(
            TOKEN_PROGRAM,
            RENT,
            &token_data(MINT, DESTINATION_OWNER, DESTINATION_BEFORE + AMOUNT, 0),
        ),
        post(
            TOKEN_PROGRAM,
            RENT,
            &token_data(MINT, DESTINATION_OWNER, DESTINATION_BEFORE + AMOUNT, 3),
        ),
        post(
            TOKEN_PROGRAM,
            RENT,
            &token_2022_data(MINT, DESTINATION_OWNER, DESTINATION_BEFORE + AMOUNT, 0),
        ),
    ];
    let mut wrong_type = token_2022_data(MINT, DESTINATION_OWNER, DESTINATION_BEFORE + AMOUNT, 0);
    wrong_type[165] = 1;
    cases.push(post(TOKEN_2022_PROGRAM, RENT, &wrong_type));
    for account in cases {
        let mut value = success();
        value["accounts"][1] = account.clone();
        assert_eq!(
            check(&value, &expected),
            deny(SimulationDenial::AccountUndecodable),
            "{account}"
        );
    }
    for (key, replacement) in [
        ("/uiTokenAmount/amount", json!("01000000")),
        ("/uiTokenAmount/amount", json!("18446744073709551616")),
        ("/uiTokenAmount/amount", json!(1_000_000)),
        ("/mint", json!("not base58")),
        ("/owner", Value::Null),
        ("/programId", json!("abc")),
    ] {
        let mut value = success();
        *value["preTokenBalances"][1].pointer_mut(key).unwrap() = replacement.clone();
        assert_eq!(
            check(&value, &expected),
            deny(SimulationDenial::AccountUndecodable),
            "{key} {replacement}"
        );
    }
}

#[test]
fn any_other_change_to_the_accounts_denies() {
    let expected = expected(TOKEN_PROGRAM);
    let credited = DESTINATION_BEFORE + AMOUNT;
    let posts = [
        post(
            TOKEN_PROGRAM,
            RENT,
            &token_data(OTHER, DESTINATION_OWNER, credited, 1),
        ),
        post(TOKEN_PROGRAM, RENT, &token_data(MINT, OTHER, credited, 1)),
        post(
            TOKEN_PROGRAM,
            RENT + 1,
            &token_data(MINT, DESTINATION_OWNER, credited, 1),
        ),
        post(
            TOKEN_PROGRAM,
            RENT,
            &token_data(MINT, DESTINATION_OWNER, credited, 2),
        ),
        post(
            TOKEN_2022_PROGRAM,
            RENT,
            &token_data(MINT, DESTINATION_OWNER, credited, 1),
        ),
    ];
    for account in posts {
        let mut value = success();
        value["accounts"][1] = account.clone();
        assert_eq!(
            check(&value, &expected),
            deny(SimulationDenial::AccountChanged),
            "{account}"
        );
    }
    for (key, replacement) in [
        ("/mint", base58(OTHER)),
        ("/owner", base58(OTHER)),
        ("/programId", base58(TOKEN_2022_PROGRAM)),
    ] {
        let mut value = success();
        *value["preTokenBalances"][0].pointer_mut(key).unwrap() = json!(replacement);
        assert_eq!(
            check(&value, &expected),
            deny(SimulationDenial::AccountChanged),
            "{key}"
        );
    }
    let mut value = success();
    value["preBalances"][2] = json!(RENT - 1);
    assert_eq!(
        check(&value, &expected),
        deny(SimulationDenial::AccountChanged)
    );
}

#[test]
fn a_token_2022_transfer_must_credit_the_full_amount() {
    let token_2022 = expected(TOKEN_2022_PROGRAM);
    assert_eq!(
        check(&simulated(TOKEN_2022_PROGRAM, AMOUNT), &token_2022),
        Ok(())
    );
    let fee = AMOUNT / 1_000;
    assert_eq!(
        check(&simulated(TOKEN_2022_PROGRAM, AMOUNT - fee), &token_2022),
        deny(SimulationDenial::DestinationDeltaMismatch)
    );
    let mut legacy_extended = simulated(TOKEN_PROGRAM, AMOUNT);
    legacy_extended["accounts"][1] = post(
        TOKEN_PROGRAM,
        RENT,
        &token_2022_data(MINT, DESTINATION_OWNER, DESTINATION_BEFORE + AMOUNT, 0),
    );
    assert_eq!(
        check(&legacy_extended, &expected(TOKEN_PROGRAM)),
        deny(SimulationDenial::AccountUndecodable)
    );
}

#[test]
fn a_response_without_the_simulation_fields_is_malformed() {
    let expected = expected(TOKEN_PROGRAM);
    let mut cases = Vec::new();
    for key in ["err", "accounts", "preTokenBalances", "preBalances"] {
        let mut value = success();
        value.as_object_mut().unwrap().remove(key);
        cases.push(value);
    }
    let mut one_account = success();
    one_account["accounts"].as_array_mut().unwrap().pop();
    cases.push(one_account);
    let mut null_balances = success();
    null_balances["preTokenBalances"] = Value::Null;
    cases.push(null_balances);
    let mut short_balances = success();
    short_balances["preBalances"] = json!([1_000_000_000u64, RENT]);
    cases.push(short_balances);
    let mut duplicate = success();
    let entry = duplicate["preTokenBalances"][0].clone();
    duplicate["preTokenBalances"]
        .as_array_mut()
        .unwrap()
        .push(entry);
    cases.push(duplicate);
    let mut unindexed = success();
    unindexed["preTokenBalances"][0]
        .as_object_mut()
        .unwrap()
        .remove("accountIndex");
    cases.push(unindexed);
    for value in cases {
        assert_eq!(
            check(&value, &expected),
            Err(Rejection::MalformedResponse),
            "{value}"
        );
    }
}

#[test]
fn expected_accounts_are_located_among_the_static_keys() {
    let message = decode_transaction(&legacy_transaction(
        AUTHORITY,
        &[crate::swig::Instruction {
            program_id: crate::swig::Pubkey::from_bytes(TOKEN_PROGRAM.0),
            accounts: [SOURCE, MINT, DESTINATION]
                .into_iter()
                .map(|address| crate::swig::AccountMeta {
                    pubkey: crate::swig::Pubkey::from_bytes(address.0),
                    is_signer: false,
                    is_writable: true,
                })
                .collect(),
            data: vec![12],
        }],
    ))
    .unwrap()
    .message;
    let transfer = expected(TOKEN_PROGRAM).transfer;
    let found = Expected::new(&message, transfer.clone()).unwrap();
    assert_eq!(message.account_keys[found.source_index], SOURCE);
    assert_eq!(message.account_keys[found.destination_index], DESTINATION);
    assert_eq!(found.accounts(), [SOURCE, DESTINATION]);
    let elsewhere = TokenTransfer {
        destination: OTHER,
        ..transfer
    };
    assert_eq!(Expected::new(&message, elsewhere), None);
}

fn simulation_reply(body: &Value) -> (u16, Value) {
    let result = match body["method"].as_str() {
        Some("getSlot") => json!(FINALIZED_SLOT),
        Some("simulateTransaction") => {
            json!({"context": {"apiVersion": "3.1.14", "slot": CONTEXT_SLOT}, "value": {"err": null}})
        }
        _ => return (400, json!({})),
    };
    (200, json!({"jsonrpc": "2.0", "id": 1, "result": result}))
}

#[tokio::test]
async fn simulation_runs_unsigned_at_finalized_commitment_with_the_token_accounts() {
    let stub = stub(simulation_reply).await;
    let source = RpcPolicySource::new(stub.url.clone(), Default::default()).unwrap();
    let value = Simulator::simulate(&source, &[1, 2, 3], [SOURCE, DESTINATION])
        .await
        .ok()
        .unwrap();
    assert_eq!(value, json!({"err": null}));
    let requests = stub.requests.lock().unwrap().clone();
    assert_eq!(
        requests,
        vec![
            json!({"jsonrpc": "2.0", "id": 1, "method": "getSlot", "params": [{"commitment": "finalized"}]}),
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "simulateTransaction",
                "params": [
                    "AQID",
                    {
                        "commitment": "finalized",
                        "encoding": "base64",
                        "sigVerify": false,
                        "replaceRecentBlockhash": true,
                        "minContextSlot": FINALIZED_SLOT,
                        "accounts": {
                            "encoding": "base64",
                            "addresses": [base58(SOURCE), base58(DESTINATION)],
                        },
                    }
                ]
            }),
        ]
    );
}

#[tokio::test]
async fn failed_or_stale_simulation_responses_are_unavailable() {
    let cases: [(crate::policy_mirror::rpc::tests::Reply, RpcReadError); 5] = [
        (|_| (503, json!({})), RpcReadError::HttpStatus(503)),
        (
            |body| match body["method"].as_str() {
                Some("getSlot") => simulation_reply(body),
                _ => (
                    200,
                    json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32602, "message": "invalid transaction"}}),
                ),
            },
            RpcReadError::Rpc(-32602),
        ),
        (
            |body| {
                let (status, mut reply) = simulation_reply(body);
                if body["method"] == "simulateTransaction" {
                    reply["result"]["context"]["slot"] = (FINALIZED_SLOT - 1).into();
                }
                (status, reply)
            },
            RpcReadError::ContextBehind,
        ),
        (
            |body| {
                let (status, mut reply) = simulation_reply(body);
                if body["method"] == "simulateTransaction" {
                    reply["result"]["value"] = Value::Null;
                }
                (status, reply)
            },
            RpcReadError::MalformedResponse,
        ),
        (
            |body| {
                let (status, mut reply) = simulation_reply(body);
                if body["method"] == "simulateTransaction" {
                    reply["result"] = json!({"value": {"err": null}});
                }
                (status, reply)
            },
            RpcReadError::MalformedResponse,
        ),
    ];
    for (reply, error) in cases {
        let stub = stub(reply).await;
        let source = RpcPolicySource::new(stub.url.clone(), Default::default()).unwrap();
        assert_eq!(
            source
                .simulate_transaction(&[1], [SOURCE, DESTINATION])
                .await,
            Err(error)
        );
        assert!(Simulator::simulate(&source, &[1], [SOURCE, DESTINATION])
            .await
            .is_err());
    }
    let none: Option<RpcPolicySource> = None;
    assert!(Simulator::simulate(&none, &[1], [SOURCE, DESTINATION])
        .await
        .is_err());
}
