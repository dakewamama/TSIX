use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use tsix_agent_payments_client::{
    events::{self, Event},
    programs::TSIX_AGENT_PAYMENTS_ID,
};

// Anchor's self-CPI instruction tag precedes its ordinary event discriminator.
const EVENT_CPI_TAG: [u8; 8] = [228, 69, 165, 46, 81, 203, 154, 29];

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
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    err: serde_json::Value,
    log_messages: Option<Vec<String>>,
    inner_instructions: Option<Vec<InnerInstructions>>,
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

pub fn decode(batch: &[Transaction], network: Network) -> Result<Vec<ChainEvent>, &'static str> {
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
        if decoded.is_empty() {
            continue;
        }
        let signature = tx
            .transaction
            .signatures
            .first()
            .ok_or("missing transaction signature")?;
        if !(64..=88).contains(&signature.len())
            || bs58::decode(signature).onto(&mut [0; 64]).ok() != Some(64)
        {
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
    }
    Ok(output)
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
}
