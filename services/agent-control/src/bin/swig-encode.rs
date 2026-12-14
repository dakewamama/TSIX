//! Development bridge that encodes Swig instructions from JSON.
//!
//! The on-chain harness in `tools/scripts` feeds it instructions and submits
//! the result, so the Rust adapter is exercised against the deployed program.
//! It is built as a separate binary of this package; the server binary does not
//! include it.

#[allow(dead_code, unused_imports)]
#[path = "../swig/mod.rs"]
mod swig;

use std::io::Read;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use swig::{AccountMeta, Actions, Instruction, Pubkey};

type Result<T> = std::result::Result<T, String>;

fn main() {
    let mut input = String::new();
    if let Err(err) = std::io::stdin().read_to_string(&mut input) {
        eprintln!("swig-encode: cannot read stdin: {err}");
        std::process::exit(1);
    }
    match encode(&input) {
        Ok(output) => println!("{output}"),
        Err(err) => {
            eprintln!("swig-encode: {err}");
            std::process::exit(1);
        }
    }
}

fn encode(input: &str) -> Result<String> {
    let request: Input =
        serde_json::from_str(input).map_err(|err| format!("invalid input: {err}"))?;
    let instruction = request.encode()?;
    serde_json::to_string(&Output::from(instruction))
        .map_err(|err| format!("cannot serialize: {err}"))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Input {
    CreateV1 {
        payer: String,
        id: String,
        authority: String,
    },
    AddAuthorityV1 {
        swig: String,
        payer: String,
        acting_authority: String,
        acting_role_id: u32,
        new_authority: String,
        actions: Vec<ActionInput>,
    },
    RemoveAuthorityV1 {
        swig: String,
        payer: String,
        acting_authority: String,
        acting_role_id: u32,
        role_to_remove: u32,
    },
    CreateSessionV1 {
        swig: String,
        payer: String,
        acting_authority: String,
        role_id: u32,
        session_key: String,
        duration: String,
    },
    SignV2 {
        swig: String,
        wallet: String,
        authority: String,
        role_id: u32,
        inner: Vec<InnerInput>,
    },
}

impl Input {
    fn encode(self) -> Result<Instruction> {
        match self {
            Self::CreateV1 {
                payer,
                id,
                authority,
            } => swig::create_v1(
                parse_pubkey(&payer)?,
                decode_hex_32(&id)?,
                parse_pubkey(&authority)?,
            )
            .map_err(|err| format!("create_v1: {err}")),

            Self::AddAuthorityV1 {
                swig,
                payer,
                acting_authority,
                acting_role_id,
                new_authority,
                actions,
            } => swig::add_authority_v1(
                parse_pubkey(&swig)?,
                parse_pubkey(&payer)?,
                parse_pubkey(&acting_authority)?,
                acting_role_id,
                parse_pubkey(&new_authority)?,
                &build_actions(&actions)?,
            )
            .map_err(|err| format!("add_authority_v1: {err}")),

            Self::RemoveAuthorityV1 {
                swig,
                payer,
                acting_authority,
                acting_role_id,
                role_to_remove,
            } => Ok(swig::remove_authority_v1(
                parse_pubkey(&swig)?,
                parse_pubkey(&payer)?,
                parse_pubkey(&acting_authority)?,
                acting_role_id,
                role_to_remove,
            )),

            Self::CreateSessionV1 {
                swig,
                payer,
                acting_authority,
                role_id,
                session_key,
                duration,
            } => Ok(swig::create_session_v1(
                parse_pubkey(&swig)?,
                parse_pubkey(&payer)?,
                parse_pubkey(&acting_authority)?,
                role_id,
                parse_pubkey(&session_key)?,
                parse_u64(&duration)?,
            )),

            Self::SignV2 {
                swig,
                wallet,
                authority,
                role_id,
                inner,
            } => {
                let inner = inner
                    .into_iter()
                    .map(InnerInput::encode)
                    .collect::<Result<Vec<_>>>()?;
                swig::sign_v2(
                    parse_pubkey(&swig)?,
                    parse_pubkey(&wallet)?,
                    parse_pubkey(&authority)?,
                    role_id,
                    &inner,
                )
                .map_err(|err| format!("sign_v2: {err}"))
            }
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ActionInput {
    All,
    Program {
        program_id: String,
    },
    TokenLimit {
        mint: String,
        amount: String,
    },
    TokenRecurringLimit {
        mint: String,
        window: String,
        recurring_amount: String,
    },
    TokenDestinationLimit {
        mint: String,
        destination: String,
        amount: String,
    },
}

fn build_actions(input: &[ActionInput]) -> Result<Actions> {
    let mut actions = Actions::new();
    for action in input {
        actions = match action {
            ActionInput::All => actions.all(),
            ActionInput::Program { program_id } => actions.program(parse_pubkey(program_id)?),
            ActionInput::TokenLimit { mint, amount } => {
                actions.token_limit(parse_pubkey(mint)?, parse_u64(amount)?)
            }
            ActionInput::TokenRecurringLimit {
                mint,
                window,
                recurring_amount,
            } => actions.token_recurring_limit(
                parse_pubkey(mint)?,
                parse_u64(window)?,
                parse_u64(recurring_amount)?,
            ),
            ActionInput::TokenDestinationLimit {
                mint,
                destination,
                amount,
            } => actions.token_destination_limit(
                parse_pubkey(mint)?,
                parse_pubkey(destination)?,
                parse_u64(amount)?,
            ),
        };
    }
    Ok(actions)
}

#[derive(Debug, Serialize, Deserialize)]
struct InnerInput {
    program: String,
    accounts: Vec<AccountInput>,
    data: String,
}

impl InnerInput {
    fn encode(self) -> Result<Instruction> {
        let accounts = self
            .accounts
            .into_iter()
            .map(|account| {
                let pubkey = parse_pubkey(&account.pubkey)?;
                Ok(AccountMeta {
                    pubkey,
                    is_signer: account.is_signer,
                    is_writable: account.is_writable,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let data = STANDARD
            .decode(self.data)
            .map_err(|err| format!("inner instruction data is not base64: {err}"))?;
        Ok(Instruction {
            program_id: parse_pubkey(&self.program)?,
            accounts,
            data,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct AccountInput {
    pubkey: String,
    is_signer: bool,
    is_writable: bool,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Output {
    program_id: String,
    accounts: Vec<AccountOutput>,
    data: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct AccountOutput {
    pubkey: String,
    is_signer: bool,
    is_writable: bool,
}

impl From<Instruction> for Output {
    fn from(instruction: Instruction) -> Self {
        Self {
            program_id: instruction.program_id.to_base58(),
            accounts: instruction
                .accounts
                .into_iter()
                .map(|account| AccountOutput {
                    pubkey: account.pubkey.to_base58(),
                    is_signer: account.is_signer,
                    is_writable: account.is_writable,
                })
                .collect(),
            data: STANDARD.encode(instruction.data),
        }
    }
}

fn parse_pubkey(text: &str) -> Result<Pubkey> {
    Pubkey::from_base58(text).map_err(|err| format!("{text}: {err}"))
}

fn parse_u64(text: &str) -> Result<u64> {
    text.parse::<u64>()
        .map_err(|err| format!("{text}: not an unsigned 64-bit amount: {err}"))
}

fn decode_hex_32(text: &str) -> Result<[u8; 32]> {
    if text.len() != 64 {
        return Err(format!("{}: id must be 64 hex characters", text));
    }
    let mut bytes = [0u8; 32];
    for (index, chunk) in text.as_bytes().chunks(2).enumerate() {
        let pair = std::str::from_utf8(chunk).map_err(|err| format!("id is not hex: {err}"))?;
        bytes[index] =
            u8::from_str_radix(pair, 16).map_err(|err| format!("id is not hex: {err}"))?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[derive(Deserialize)]
    struct Fixtures {
        cases: Vec<FixtureCase>,
    }

    #[derive(Deserialize)]
    struct FixtureCase {
        name: String,
        input: Input,
        expected: Output,
    }

    #[test]
    fn fixtures_match_reference_sdk() {
        let path = format!(
            "{}/tests/fixtures/swig/instructions.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let raw = fs::read_to_string(&path).expect("read Swig fixtures");
        let fixtures: Fixtures = serde_json::from_str(&raw).expect("parse Swig fixtures");

        for case in fixtures.cases {
            let input = serde_json::to_string(&case.input).expect("serialize input");
            let output = encode(&input).expect("encode instruction");
            let actual: Output = serde_json::from_str(&output).expect("parse output");
            assert_eq!(actual, case.expected, "fixture {}", case.name);
        }
    }
}
