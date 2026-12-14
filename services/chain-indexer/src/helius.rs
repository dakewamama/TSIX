use std::collections::HashSet;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use tsix_agent_payments_client::{
    events::{self, Event},
    programs::TSIX_AGENT_PAYMENTS_ID,
};

// Anchor's self-CPI instruction tag precedes its ordinary event discriminator.
const EVENT_CPI_TAG: [u8; 8] = [228, 69, 165, 46, 81, 203, 154, 29];

/// Deployed Swig program ID on devnet and localnet.
pub const SWIG_PROGRAM_ID: &str = "swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB";

pub fn parse_watched_accounts(raw: &str) -> Result<HashSet<String>, &'static str> {
    let mut accounts = HashSet::new();
    for entry in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !valid_pubkey(entry) {
            return Err("invalid watched Swig policy account address");
        }
        accounts.insert(entry.to_owned());
    }
    Ok(accounts)
}

fn valid_pubkey(address: &str) -> bool {
    (32..=44).contains(&address.len())
        && bs58::decode(address).onto(&mut [0; 32]).ok() == Some(32)
}

fn valid_signature(signature: &str) -> bool {
    (64..=88).contains(&signature.len())
        && bs58::decode(signature).onto(&mut [0; 64]).ok() == Some(64)
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Network {
    SolanaDevnet,
    SolanaLocalnet,
}

impl Network {
    pub fn label(self) -> &'static str {
        match self {
            Self::SolanaDevnet => "solana-devnet",
            Self::SolanaLocalnet => "solana-localnet",
        }
    }
}

#[derive(Deserialize)]
pub struct Transaction {
    slot: u64,
    transaction: SignedTransaction,
    meta: Meta,
}

impl Transaction {
    pub fn matches_successful(&self, signature: &str, slot: u64) -> bool {
        self.slot == slot
            && self.transaction.signatures.first().map(String::as_str) == Some(signature)
            && self.meta.err.is_null()
    }
}

#[derive(Deserialize)]
struct SignedTransaction {
    signatures: Vec<String>,
    #[serde(default)]
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default, rename = "accountKeys")]
    account_keys: Vec<AccountKey>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AccountKey {
    Parsed { pubkey: String },
    Raw(String),
}

impl AccountKey {
    fn pubkey(&self) -> &str {
        match self {
            Self::Parsed { pubkey } => pubkey,
            Self::Raw(pubkey) => pubkey,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    err: serde_json::Value,
    log_messages: Option<Vec<String>>,
    inner_instructions: Option<Vec<InnerInstructions>>,
    #[serde(default)]
    account_updates: Option<Vec<AccountUpdate>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountUpdate {
    account: String,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default, alias = "data_base64")]
    data_base64: Option<String>,
    lamports: u64,
    #[serde(default)]
    commitment: Option<String>,
}

#[derive(Deserialize)]
struct InnerInstructions {
    index: u8,
    instructions: Vec<InnerInstruction>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InnerInstruction {
    program_id: String,
    data: Option<String>,
}

#[derive(Serialize)]
pub struct ChainEvent {
    version: u8,
    network: Network,
    program: String,
    signature: String,
    slot: String,
    source: Source,
    #[serde(flatten)]
    event: EventData,
}

impl ChainEvent {
    pub fn transaction(&self) -> (&str, &str) {
        (&self.signature, &self.slot)
    }

    pub fn event_id(&self) -> String {
        use sha2::{Digest, Sha256};

        let position = match self.source {
            Source::Log { log_index } => format!("log:{log_index}"),
            Source::InnerInstruction {
                instruction_index,
                inner_index,
            } => {
                format!("inner:{instruction_index}:{inner_index}")
            }
            Source::AccountUpdate { account_index } => format!("account:{account_index}"),
        };
        let key = format!("{}:{}:{position}", self.network.label(), self.signature);
        format!("{:x}", Sha256::digest(key))
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Source {
    Log {
        log_index: usize,
    },
    InnerInstruction {
        instruction_index: u8,
        inner_index: usize,
    },
    AccountUpdate {
        account_index: usize,
    },
}

type LocatedEvent = (Source, Event);

#[derive(Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
enum EventData {
    AgentRegistered {
        owner: String,
        agent: String,
        registration: String,
    },
    PaymentExecuted {
        owner: String,
        agent: String,
        merchant: String,
        asset: String,
        receipt: String,
        payment_id: String,
        amount: String,
    },
    PolicyAccountChanged {
        account: String,
        slot: String,
        commitment: String,
        data_base64: String,
        lamports: String,
    },
}

impl From<Event> for EventData {
    fn from(event: Event) -> Self {
        match event {
            Event::AgentRegistered(event) => Self::AgentRegistered {
                owner: event.owner.to_string(),
                agent: event.agent.to_string(),
                registration: event.registration.to_string(),
            },
            Event::PaymentExecuted(event) => Self::PaymentExecuted {
                owner: event.owner.to_string(),
                agent: event.agent.to_string(),
                merchant: event.merchant.to_string(),
                asset: event.mint.to_string(),
                receipt: event.receipt.to_string(),
                payment_id: event
                    .payment_id
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect(),
                amount: event.amount.to_string(),
            },
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn policy_account_changed_event(
    network: Network,
    signature: String,
    slot: u64,
    account_index: usize,
    account: String,
    commitment: &str,
    data_base64: String,
    lamports: u64,
) -> Result<ChainEvent, &'static str> {
    if !valid_signature(&signature) {
        return Err("invalid transaction signature");
    }
    if !valid_pubkey(&account) {
        return Err("invalid policy account address");
    }
    if !matches!(commitment, "confirmed" | "finalized") {
        return Err("invalid policy account commitment");
    }
    STANDARD
        .decode(&data_base64)
        .map_err(|_| "invalid policy account base64 data")?;
    let slot = slot.to_string();
    Ok(ChainEvent {
        version: 1,
        network,
        program: SWIG_PROGRAM_ID.to_owned(),
        signature,
        slot: slot.clone(),
        source: Source::AccountUpdate { account_index },
        event: EventData::PolicyAccountChanged {
            account,
            slot,
            commitment: commitment.to_owned(),
            data_base64,
            lamports: lamports.to_string(),
        },
    })
}

pub fn decode(batch: &[Transaction], network: Network) -> Result<Vec<ChainEvent>, &'static str> {
    decode_with_policy_accounts(batch, network, &HashSet::new())
}

pub fn decode_with_policy_accounts(
    batch: &[Transaction],
    network: Network,
    watched_accounts: &HashSet<String>,
) -> Result<Vec<ChainEvent>, &'static str> {
    let program = TSIX_AGENT_PAYMENTS_ID.to_string();
    let mut output = Vec::new();
    for tx in batch.iter().filter(|tx| tx.meta.err.is_null()) {
        let cpi = decode_inner(
            tx.meta.inner_instructions.as_deref().unwrap_or_default(),
            &program,
        )?;
        let decoded = match cpi {
            Some(events) => events,
            None => decode_logs(
                tx.meta.log_messages.as_deref().unwrap_or_default(),
                &program,
            )?,
        };
        let policy_updates = decode_policy_updates(tx, watched_accounts)?;
        if decoded.is_empty() && policy_updates.is_empty() {
            continue;
        }
        let signature = tx
            .transaction
            .signatures
            .first()
            .ok_or("missing transaction signature")?;
        if !valid_signature(signature) {
            return Err("invalid transaction signature");
        }
        output.extend(decoded.into_iter().map(|(source, event)| ChainEvent {
            version: 1,
            network,
            program: program.clone(),
            signature: signature.clone(),
            slot: tx.slot.to_string(),
            source,
            event: event.into(),
        }));
        for (account_index, update) in policy_updates {
            output.push(policy_account_changed_event(
                network,
                signature.clone(),
                tx.slot,
                account_index,
                update.account,
                &update.commitment,
                update.data_base64,
                update.lamports,
            )?);
        }
    }
    Ok(output)
}

struct DecodedPolicyUpdate {
    account: String,
    commitment: String,
    data_base64: String,
    lamports: u64,
}

fn decode_policy_updates(
    tx: &Transaction,
    watched_accounts: &HashSet<String>,
) -> Result<Vec<(usize, DecodedPolicyUpdate)>, &'static str> {
    if watched_accounts.is_empty() {
        return Ok(Vec::new());
    }
    let Some(updates) = tx.meta.account_updates.as_deref() else {
        return Ok(Vec::new());
    };
    let mut results = Vec::new();
    for (fallback_index, update) in updates.iter().enumerate() {
        if !watched_accounts.contains(&update.account) {
            continue;
        }
        let data_base64 = update.data_base64.clone().unwrap_or_default();
        let closed = update.lamports == 0 && data_base64.is_empty();
        if !closed && update.owner.as_deref() != Some(SWIG_PROGRAM_ID) {
            continue;
        }
        let commitment = update
            .commitment
            .clone()
            .unwrap_or_else(|| "finalized".to_owned());
        let account_index = tx
            .transaction
            .message
            .as_ref()
            .and_then(|msg| {
                msg.account_keys
                    .iter()
                    .position(|key| key.pubkey() == update.account)
            })
            .unwrap_or(fallback_index);
        results.push((
            account_index,
            DecodedPolicyUpdate {
                account: update.account.clone(),
                commitment,
                data_base64,
                lamports: update.lamports,
            },
        ));
    }
    Ok(results)
}

fn decode_inner(
    groups: &[InnerInstructions],
    program: &str,
) -> Result<Option<Vec<LocatedEvent>>, &'static str> {
    let mut decoded = None;
    for group in groups {
        for (inner_index, instruction) in group.instructions.iter().enumerate() {
            let Some(data) = instruction
                .data
                .as_deref()
                .filter(|_| instruction.program_id == program)
            else {
                continue;
            };
            // A Solana transaction is at most 1,232 bytes including its instruction data.
            if data.len() > 1700 {
                return Err("inner instruction encoding exceeds transaction size");
            }
            let bytes = bs58::decode(data)
                .into_vec()
                .map_err(|_| "invalid inner instruction encoding")?;
            let Some(payload) = bytes.strip_prefix(&EVENT_CPI_TAG) else {
                continue;
            };
            let records = decoded.get_or_insert_with(Vec::new);
            if let Some(event) =
                events::decode(payload).map_err(|_| "invalid inner event payload")?
            {
                records.push((
                    Source::InnerInstruction {
                        instruction_index: group.index,
                        inner_index,
                    },
                    event,
                ));
            }
        }
    }
    Ok(decoded)
}

fn decode_logs(logs: &[String], program: &str) -> Result<Vec<LocatedEvent>, &'static str> {
    let mut output = Vec::new();
    let mut stack = Vec::new();
    for (log_index, line) in logs.iter().enumerate() {
        let program_line = line
            .strip_prefix("Program ")
            .and_then(|line| line.split_once(' '))
            .filter(|(id, _)| {
                (32..=44).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
            });
        if let Some((id, message)) = program_line {
            if let Some(depth) = message
                .strip_prefix("invoke [")
                .and_then(|depth| depth.strip_suffix(']'))
            {
                if depth.parse::<usize>().ok() != Some(stack.len() + 1) {
                    return Err("invalid program invocation depth");
                }
                stack.push((id, output.len()));
            } else if message == "success" || message.starts_with("failed: ") {
                let (active, before) = stack.pop().ok_or("unmatched program completion")?;
                if active != id {
                    return Err("program completion does not match invocation");
                }
                if message != "success" {
                    output.truncate(before);
                }
            }
        }
        if stack.last().is_some_and(|(active, _)| *active == program) {
            if let Some(data) = line.strip_prefix("Program data: ") {
                let bytes = STANDARD
                    .decode(data)
                    .map_err(|_| "invalid program data encoding")?;
                if let Some(event) =
                    events::decode(&bytes).map_err(|_| "invalid log event payload")?
                {
                    output.push((Source::Log { log_index }, event));
                }
            }
        }
    }
    if !stack.is_empty() {
        return Err("incomplete program log");
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn raw_batch() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/capstone-devnet-raw.json")).unwrap()
    }

    fn expected() -> Value {
        serde_json::from_str(include_str!(
            "../tests/fixtures/capstone-devnet-events.json"
        ))
        .unwrap()
    }

    fn decode_fixture(raw: Value) -> Result<Value, &'static str> {
        let batch: Vec<Transaction> = serde_json::from_value(raw).unwrap();
        decode(&batch, Network::SolanaDevnet).map(|events| serde_json::to_value(events).unwrap())
    }

    #[test]
    fn decodes_both_recorded_devnet_transactions() {
        assert_eq!(decode_fixture(raw_batch()).unwrap(), expected());
    }

    #[test]
    fn prefers_event_cpi_over_logs_and_records_its_position() {
        let mut raw = raw_batch();
        let encoded_log = raw[0]["meta"]["logMessages"][4].as_str().unwrap();
        let mut bytes = EVENT_CPI_TAG.to_vec();
        bytes.extend(
            STANDARD
                .decode(encoded_log.strip_prefix("Program data: ").unwrap())
                .unwrap(),
        );
        raw[0]["meta"]["innerInstructions"][0]["instructions"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "programId": TSIX_AGENT_PAYMENTS_ID.to_string(),
                "data": bs58::encode(bytes).into_string(),
            }));
        let mut want = expected();
        want[0]["source"] =
            json!({"kind":"inner_instruction","instruction_index":0,"inner_index":1});
        assert_eq!(decode_fixture(raw).unwrap(), want);
    }

    #[test]
    fn ignores_data_emitted_by_another_program() {
        let mut raw = raw_batch();
        let logs = raw[0]["meta"]["logMessages"].as_array_mut().unwrap();
        logs.swap(3, 4);
        assert_eq!(decode_fixture(raw).unwrap(), json!([expected()[1]]));
    }

    #[test]
    fn ignores_events_from_a_failed_transaction() {
        let mut raw = raw_batch();
        raw[1]["meta"]["err"] = json!({"InstructionError":[0,"InvalidArgument"]});
        assert_eq!(decode_fixture(raw).unwrap(), json!([expected()[0]]));
    }

    #[test]
    fn rejects_truncated_logs_and_invalid_signatures() {
        let mut raw = raw_batch();
        raw[0]["meta"]["logMessages"].as_array_mut().unwrap().pop();
        assert_eq!(decode_fixture(raw), Err("incomplete program log"));
        let mut raw = raw_batch();
        raw[0]["transaction"]["signatures"] = json!(["1".repeat(65)]);
        assert_eq!(decode_fixture(raw), Err("invalid transaction signature"));
    }

    #[test]
    fn parses_and_validates_watched_swig_policy_accounts() {
        let acct_a = bs58::encode([0x5a; 32]).into_string();
        let acct_b = bs58::encode([0x7b; 32]).into_string();
        let parsed = parse_watched_accounts(&format!(" {acct_a} , , {acct_b} , {acct_a} ")).unwrap();
        assert_eq!(parsed.len(), 2);
        assert!(parsed.contains(&acct_a));
        assert!(parsed.contains(&acct_b));
        assert!(parse_watched_accounts("").unwrap().is_empty());
        assert_eq!(
            parse_watched_accounts("not-a-valid-address"),
            Err("invalid watched Swig policy account address")
        );
    }

    #[test]
    fn decodes_and_emits_policy_account_changed_for_watched_swig_accounts() {
        let watched_account = bs58::encode([0x5a; 32]).into_string();
        let unwatched_account = bs58::encode([0x99; 32]).into_string();
        let signature = bs58::encode([0x42; 64]).into_string();
        let payload_b64 = STANDARD.encode([1u8, 254, 9, 9, 0, 0]);
        let watched = HashSet::from([watched_account.clone()]);

        let raw = json!([
            {
                "slot": 528707100,
                "transaction": {
                    "signatures": [signature],
                    "message": {
                        "accountKeys": [
                            {"pubkey": SWIG_PROGRAM_ID, "writable": false},
                            {"pubkey": watched_account, "writable": true}
                        ]
                    }
                },
                "meta": {
                    "err": null,
                    "logMessages": [],
                    "innerInstructions": [],
                    "accountUpdates": [
                        {
                            "account": unwatched_account,
                            "owner": SWIG_PROGRAM_ID,
                            "dataBase64": payload_b64,
                            "lamports": 1000
                        },
                        {
                            "account": watched_account,
                            "owner": SWIG_PROGRAM_ID,
                            "dataBase64": payload_b64,
                            "lamports": 3000000,
                            "commitment": "finalized"
                        }
                    ]
                }
            }
        ]);

        let batch: Vec<Transaction> = serde_json::from_value(raw).unwrap();
        let events = decode_with_policy_accounts(&batch, Network::SolanaDevnet, &watched).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_id().len(), 64);
        assert_eq!(
            serde_json::to_value(&events[0]).unwrap(),
            json!({
                "type": "policy_account_changed",
                "version": 1,
                "network": "solana-devnet",
                "program": SWIG_PROGRAM_ID,
                "signature": signature,
                "slot": "528707100",
                "source": {
                    "kind": "account_update",
                    "account_index": 1
                },
                "data": {
                    "account": watched_account,
                    "slot": "528707100",
                    "commitment": "finalized",
                    "data_base64": payload_b64,
                    "lamports": "3000000"
                }
            })
        );
    }

    #[test]
    fn policy_account_changed_handles_closed_accounts_and_rejects_bad_updates() {
        let watched_account = bs58::encode([0x5a; 32]).into_string();
        let signature = bs58::encode([0x43; 64]).into_string();
        let watched = HashSet::from([watched_account.clone()]);

        // Closed account (0 lamports, empty data) emits even without Swig owner.
        let closed = json!([{
            "slot": 528707200,
            "transaction": { "signatures": [signature] },
            "meta": {
                "err": null,
                "accountUpdates": [{
                    "account": watched_account,
                    "lamports": 0
                }]
            }
        }]);
        let batch: Vec<Transaction> = serde_json::from_value(closed).unwrap();
        let events = decode_with_policy_accounts(&batch, Network::SolanaLocalnet, &watched).unwrap();
        assert_eq!(events.len(), 1);
        let value = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(value["type"], "policy_account_changed");
        assert_eq!(value["data"]["data_base64"], "");
        assert_eq!(value["data"]["lamports"], "0");
        assert_eq!(value["data"]["commitment"], "finalized");

        // Non-Swig owner with non-zero lamports is ignored.
        let wrong_owner = json!([{
            "slot": 528707201,
            "transaction": { "signatures": [signature] },
            "meta": {
                "err": null,
                "accountUpdates": [{
                    "account": watched_account,
                    "owner": "11111111111111111111111111111111",
                    "dataBase64": STANDARD.encode([1u8, 2, 3]),
                    "lamports": 1000
                }]
            }
        }]);
        let batch: Vec<Transaction> = serde_json::from_value(wrong_owner).unwrap();
        assert!(decode_with_policy_accounts(&batch, Network::SolanaLocalnet, &watched)
            .unwrap()
            .is_empty());

        // Invalid base64 is rejected.
        let bad_b64 = json!([{
            "slot": 528707202,
            "transaction": { "signatures": [signature] },
            "meta": {
                "err": null,
                "accountUpdates": [{
                    "account": watched_account,
                    "owner": SWIG_PROGRAM_ID,
                    "dataBase64": "%%%not-base64%%%",
                    "lamports": 1000
                }]
            }
        }]);
        let batch: Vec<Transaction> = serde_json::from_value(bad_b64).unwrap();
        assert_eq!(
            decode_with_policy_accounts(&batch, Network::SolanaLocalnet, &watched).err(),
            Some("invalid policy account base64 data")
        );
    }
}
