//! Test-only JSON bridge for the PP-03 Surfpool proof.
//!
//! The harness feeds JSON on stdin and receives instruction bytes plus the
//! derived PDAs. Every instruction is produced by `tsix_subscriptions`, so the
//! adapter is exercised against the deployed Solana Subscriptions program.

use std::io::Read;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::json;
use solana_address::Address;
use solana_instruction::Instruction;
use subscriptions::accounts::SubscriptionAuthority;
use tsix_subscriptions::{
    cancel_subscription_instruction, init_subscription_authority_instruction,
    subscribe_instruction, subscription_authority_pda, transfer_subscription_instruction, LivePlan,
    PlanSpec, SubscriptionAccounts, SubscriptionSnapshot,
};

type Result<T> = std::result::Result<T, String>;

fn main() {
    let mut input = String::new();
    if let Err(err) = std::io::stdin().read_to_string(&mut input) {
        eprintln!("pp03-encode: cannot read stdin: {err}");
        std::process::exit(1);
    }
    match run(&input) {
        Ok(output) => println!("{output}"),
        Err(err) => {
            eprintln!("pp03-encode: {err}");
            std::process::exit(1);
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Input {
    CreatePlan {
        owner: String,
        plan_id: u64,
        mint: String,
        invoice_amount: String,
        keeper_fee: String,
        period_hours: u64,
        merchant_destination: String,
        keeper_destination: String,
        keeper_puller: String,
        metadata_uri: String,
    },
    InitSubscriptionAuthority {
        owner: String,
        mint: String,
        user_ata: String,
    },
    Subscribe {
        plan_data: String,
        subscriber: String,
        subscription_authority_init_id: i64,
    },
    TransferSubscription {
        subscription: String,
        plan: String,
        subscription_authority: String,
        delegator: String,
        delegator_ata: String,
        receiver_ata: String,
        caller: String,
        mint: String,
        amount: String,
    },
    CancelSubscription {
        subscriber: String,
        plan: String,
        subscription: String,
    },
    DecodePlan {
        data: String,
    },
    DecodeSubscription {
        data: String,
    },
    DecodeSubscriptionAuthority {
        data: String,
    },
    PullPlan {
        invoice_amount: String,
        keeper_fee: String,
        period_hours: u64,
        amount_pulled_in_period: String,
    },
}

fn run(raw: &str) -> Result<String> {
    let request: Input =
        serde_json::from_str(raw).map_err(|err| format!("invalid input: {err}"))?;
    let output = match request {
        Input::CreatePlan {
            owner,
            plan_id,
            mint,
            invoice_amount,
            keeper_fee,
            period_hours,
            merchant_destination,
            keeper_destination,
            keeper_puller,
            metadata_uri,
        } => {
            let spec = PlanSpec {
                owner: address(&owner)?,
                plan_id,
                mint: address(&mint)?,
                invoice_amount: amount(&invoice_amount, "invoice_amount")?,
                keeper_fee: amount(&keeper_fee, "keeper_fee")?,
                period_hours,
                merchant_destination: address(&merchant_destination)?,
                keeper_destination: address(&keeper_destination)?,
                keeper_puller: address(&keeper_puller)?,
                metadata_uri,
            };
            let instruction = spec.create_plan_instruction().map_err(stringify)?;
            json!({
                "instruction": instruction_json(&instruction),
                "plan_pda": spec.plan_pda().to_string(),
            })
        }
        Input::InitSubscriptionAuthority {
            owner,
            mint,
            user_ata,
        } => {
            let owner = address(&owner)?;
            let mint = address(&mint)?;
            let instruction =
                init_subscription_authority_instruction(owner, mint, address(&user_ata)?);
            json!({
                "instruction": instruction_json(&instruction),
                "subscription_authority": subscription_authority_pda(owner, mint).to_string(),
            })
        }
        Input::Subscribe {
            plan_data,
            subscriber,
            subscription_authority_init_id,
        } => {
            let live = LivePlan::decode(&decode_data(&plan_data)?).map_err(stringify)?;
            let mut spec = spec_for(&live);
            spec.owner = live.owner;
            let (instruction, subscription) = subscribe_instruction(
                &spec,
                address(&subscriber)?,
                &live,
                subscription_authority_init_id,
            )
            .map_err(stringify)?;
            json!({
                "instruction": instruction_json(&instruction),
                "subscription": subscription.to_string(),
            })
        }
        Input::TransferSubscription {
            subscription,
            plan,
            subscription_authority,
            delegator,
            delegator_ata,
            receiver_ata,
            caller,
            mint,
            amount: amount_text,
        } => {
            let accounts = SubscriptionAccounts {
                subscription: address(&subscription)?,
                plan: address(&plan)?,
                subscription_authority: address(&subscription_authority)?,
                delegator: address(&delegator)?,
                delegator_ata: address(&delegator_ata)?,
                receiver_ata: address(&receiver_ata)?,
                caller: address(&caller)?,
                mint: address(&mint)?,
            };
            let instruction =
                transfer_subscription_instruction(&accounts, amount(&amount_text, "amount")?);
            json!({ "instruction": instruction_json(&instruction) })
        }
        Input::CancelSubscription {
            subscriber,
            plan,
            subscription,
        } => {
            let instruction = cancel_subscription_instruction(
                address(&subscriber)?,
                address(&plan)?,
                address(&subscription)?,
            );
            json!({ "instruction": instruction_json(&instruction) })
        }
        Input::DecodePlan { data } => {
            let live = LivePlan::decode(&decode_data(&data)?).map_err(stringify)?;
            json!({
                "owner": live.owner.to_string(),
                "plan_id": live.plan_id,
                "bump": live.bump,
                "mint": live.mint.to_string(),
                "amount": live.amount.to_string(),
                "period_hours": live.period_hours,
                "created_at": live.created_at,
            })
        }
        Input::DecodeSubscription { data } => {
            let snapshot = SubscriptionSnapshot::decode(&decode_data(&data)?).map_err(stringify)?;
            json!({
                "amount": snapshot.amount.to_string(),
                "period_hours": snapshot.period_hours,
                "amount_pulled_in_period": snapshot.amount_pulled_in_period.to_string(),
                "current_period_start_ts": snapshot.current_period_start_ts,
                "expires_at_ts": snapshot.expires_at_ts,
            })
        }
        Input::DecodeSubscriptionAuthority { data } => {
            let authority = SubscriptionAuthority::from_bytes(&decode_data(&data)?)
                .map_err(|err| format!("invalid subscription authority: {err}"))?;
            json!({
                "user": authority.user.to_string(),
                "mint": authority.token_mint.to_string(),
                "init_id": authority.init_id,
            })
        }
        Input::PullPlan {
            invoice_amount,
            keeper_fee,
            period_hours,
            amount_pulled_in_period,
        } => {
            let mut spec = spec_for(&LivePlan {
                owner: Address::default(),
                plan_id: 0,
                bump: 0,
                mint: Address::default(),
                amount: 0,
                period_hours,
                created_at: 0,
            });
            spec.invoice_amount = amount(&invoice_amount, "invoice_amount")?;
            spec.keeper_fee = amount(&keeper_fee, "keeper_fee")?;
            let snapshot = SubscriptionSnapshot {
                amount: spec.amount_per_period().map_err(stringify)?,
                period_hours,
                amount_pulled_in_period: amount(
                    &amount_pulled_in_period,
                    "amount_pulled_in_period",
                )?,
                current_period_start_ts: 0,
                expires_at_ts: 0,
            };
            let shares = spec.pull_plan(&snapshot).map_err(stringify)?;
            json!({
                "merchant": shares.merchant.to_string(),
                "keeper": shares.keeper.to_string(),
            })
        }
    };
    serde_json::to_string(&output).map_err(|err| format!("cannot serialize: {err}"))
}

fn spec_for(live: &LivePlan) -> PlanSpec {
    PlanSpec {
        owner: live.owner,
        plan_id: live.plan_id,
        mint: live.mint,
        invoice_amount: live.amount,
        keeper_fee: 0,
        period_hours: live.period_hours,
        merchant_destination: Address::new_from_array([1; 32]),
        keeper_destination: Address::new_from_array([2; 32]),
        keeper_puller: Address::new_from_array([3; 32]),
        metadata_uri: String::new(),
    }
}

#[derive(Serialize)]
struct InstructionJson {
    program_id: String,
    accounts: Vec<AccountJson>,
    data: String,
}

#[derive(Serialize)]
struct AccountJson {
    pubkey: String,
    is_signer: bool,
    is_writable: bool,
}

fn instruction_json(instruction: &Instruction) -> InstructionJson {
    InstructionJson {
        program_id: instruction.program_id.to_string(),
        accounts: instruction
            .accounts
            .iter()
            .map(|account| AccountJson {
                pubkey: account.pubkey.to_string(),
                is_signer: account.is_signer,
                is_writable: account.is_writable,
            })
            .collect(),
        data: STANDARD.encode(&instruction.data),
    }
}

fn address(value: &str) -> Result<Address> {
    value
        .parse()
        .map_err(|_| format!("invalid address: {value}"))
}

fn amount(value: &str, field: &str) -> Result<u64> {
    value
        .parse()
        .map_err(|_| format!("{field} is not a u64 decimal string"))
}

fn decode_data(value: &str) -> Result<Vec<u8>> {
    STANDARD
        .decode(value)
        .map_err(|_| "data is not base64".to_string())
}

fn stringify(error: impl ToString) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsix_subscriptions::PlanError;

    const DATA: &str = "AQID";

    #[test]
    fn rejects_unknown_kind() {
        let err = run(r#"{"kind":"unknown"}"#).unwrap_err();
        assert!(err.contains("invalid input"));
    }

    #[test]
    fn rejects_bad_amounts() {
        let err = run(r#"{
            "kind":"pull_plan",
            "invoice_amount":"1.5",
            "keeper_fee":"0",
            "period_hours":24,
            "amount_pulled_in_period":"0"
        }"#)
        .unwrap_err();
        assert!(err.contains("invoice_amount"));
        assert_eq!(decode_data(DATA).unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn pull_plan_reports_both_shares() {
        let output = run(r#"{
            "kind":"pull_plan",
            "invoice_amount":"50000000",
            "keeper_fee":"500000",
            "period_hours":24,
            "amount_pulled_in_period":"0"
        }"#)
        .unwrap();
        assert_eq!(output, r#"{"keeper":"500000","merchant":"50000000"}"#);
    }

    #[test]
    fn pull_plan_reports_the_refusal() {
        let err = run(r#"{
            "kind":"pull_plan",
            "invoice_amount":"50000000",
            "keeper_fee":"500000",
            "period_hours":24,
            "amount_pulled_in_period":"50500000"
        }"#)
        .unwrap_err();
        assert!(err.contains("already collected"));
    }

    #[test]
    fn plan_error_is_reported() {
        let err = run(r#"{
            "kind":"create_plan",
            "owner":"11111111111111111111111111111111",
            "plan_id":1,
            "mint":"11111111111111111111111111111111",
            "invoice_amount":"0",
            "keeper_fee":"0",
            "period_hours":24,
            "merchant_destination":"11111111111111111111111111111111",
            "keeper_destination":"11111111111111111111111111111111",
            "keeper_puller":"11111111111111111111111111111111",
            "metadata_uri":""
        }"#)
        .unwrap_err();
        assert!(err.contains("invoice amount"));
    }

    #[test]
    fn plan_error_helper_is_stable() {
        assert_eq!(
            stringify(PlanError::ZeroInvoice),
            "invoice amount must be greater than zero"
        );
    }
}
