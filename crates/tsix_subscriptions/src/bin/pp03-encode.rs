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
    subscribe_instruction, subscription_authority_pda, transfer_subscription_instruction,
    CycleAccounts, LivePlan, PlanSpec, SubscriptionAccounts, SubscriptionSnapshot, TokenProgram,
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
        #[serde(default)]
        token_program: Option<String>,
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
        #[serde(default)]
        token_program: Option<String>,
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
        now: i64,
        plan: PlanJson,
        subscription: SubscriptionJson,
    },
    PullCycle {
        invoice_amount: String,
        keeper_fee: String,
        now: i64,
        plan: PlanJson,
        subscription: SubscriptionJson,
        subscription_pda: String,
        subscription_authority: String,
        delegator: String,
        delegator_ata: String,
        merchant_ata: String,
        keeper_ata: String,
        caller: String,
        #[serde(default)]
        token_program: Option<String>,
    },
}

/// A plan as `decode_plan` reports it.
#[derive(Debug, Deserialize)]
struct PlanJson {
    owner: String,
    plan_id: u64,
    bump: u8,
    mint: String,
    amount: String,
    period_hours: u64,
    created_at: i64,
    end_ts: i64,
}

impl PlanJson {
    fn live(&self) -> Result<LivePlan> {
        Ok(LivePlan {
            owner: address(&self.owner)?,
            plan_id: self.plan_id,
            bump: self.bump,
            mint: address(&self.mint)?,
            amount: amount(&self.amount, "plan.amount")?,
            period_hours: self.period_hours,
            created_at: self.created_at,
            end_ts: self.end_ts,
        })
    }
}

/// A subscription as `decode_subscription` reports it.
#[derive(Debug, Deserialize)]
struct SubscriptionJson {
    amount: String,
    period_hours: u64,
    created_at: i64,
    amount_pulled_in_period: String,
    current_period_start_ts: i64,
    expires_at_ts: i64,
}

impl SubscriptionJson {
    fn snapshot(&self) -> Result<SubscriptionSnapshot> {
        Ok(SubscriptionSnapshot {
            amount: amount(&self.amount, "subscription.amount")?,
            period_hours: self.period_hours,
            created_at: self.created_at,
            amount_pulled_in_period: amount(
                &self.amount_pulled_in_period,
                "subscription.amount_pulled_in_period",
            )?,
            current_period_start_ts: self.current_period_start_ts,
            expires_at_ts: self.expires_at_ts,
        })
    }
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
            token_program,
        } => {
            let owner = address(&owner)?;
            let mint = address(&mint)?;
            let instruction = init_subscription_authority_instruction(
                owner,
                mint,
                address(&user_ata)?,
                token_program_for(token_program.as_deref())?,
            );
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
            token_program,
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
                token_program: token_program_for(token_program.as_deref())?,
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
                "end_ts": live.end_ts,
            })
        }
        Input::DecodeSubscription { data } => {
            let snapshot = SubscriptionSnapshot::decode(&decode_data(&data)?).map_err(stringify)?;
            json!({
                "amount": snapshot.amount.to_string(),
                "period_hours": snapshot.period_hours,
                "created_at": snapshot.created_at,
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
            now,
            plan,
            subscription,
        } => {
            let live = plan.live()?;
            let spec = pull_spec(&live, &invoice_amount, &keeper_fee)?;
            let shares = spec
                .pull_plan(&live, &subscription.snapshot()?, now)
                .map_err(stringify)?;
            json!({
                "merchant": shares.merchant.to_string(),
                "keeper": shares.keeper.to_string(),
            })
        }
        Input::PullCycle {
            invoice_amount,
            keeper_fee,
            now,
            plan,
            subscription,
            subscription_pda,
            subscription_authority,
            delegator,
            delegator_ata,
            merchant_ata,
            keeper_ata,
            caller,
            token_program,
        } => {
            let live = plan.live()?;
            let spec = pull_spec(&live, &invoice_amount, &keeper_fee)?;
            let accounts = CycleAccounts {
                subscription: address(&subscription_pda)?,
                plan: live.plan_pda(),
                subscription_authority: address(&subscription_authority)?,
                delegator: address(&delegator)?,
                delegator_ata: address(&delegator_ata)?,
                merchant_ata: address(&merchant_ata)?,
                keeper_ata: address(&keeper_ata)?,
                caller: address(&caller)?,
                mint: live.mint,
                token_program: token_program_for(token_program.as_deref())?,
            };
            let (shares, instructions) = spec
                .pull_cycle_instructions(&live, &subscription.snapshot()?, now, &accounts)
                .map_err(stringify)?;
            json!({
                "merchant": shares.merchant.to_string(),
                "keeper": shares.keeper.to_string(),
                "instructions": instructions.iter().map(instruction_json).collect::<Vec<_>>(),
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

fn pull_spec(live: &LivePlan, invoice_amount: &str, keeper_fee: &str) -> Result<PlanSpec> {
    let mut spec = spec_for(live);
    spec.invoice_amount = amount(invoice_amount, "invoice_amount")?;
    spec.keeper_fee = amount(keeper_fee, "keeper_fee")?;
    Ok(spec)
}

fn token_program_for(value: Option<&str>) -> Result<TokenProgram> {
    match value {
        None => Ok(TokenProgram::default()),
        Some(value) => TokenProgram::try_from(address(value)?).map_err(stringify),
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

    const SYSTEM: &str = "11111111111111111111111111111111";
    const START: i64 = 1_700_000_000;

    fn pull_input(subscription_amount: &str, pulled: &str, now: i64) -> serde_json::Value {
        json!({
            "kind": "pull_plan",
            "invoice_amount": "50000000",
            "keeper_fee": "500000",
            "now": now,
            "plan": {
                "owner": SYSTEM,
                "plan_id": 1,
                "bump": 255,
                "mint": SYSTEM,
                "amount": "50500000",
                "period_hours": 1,
                "created_at": START,
                "end_ts": 0,
            },
            "subscription": {
                "amount": subscription_amount,
                "period_hours": 1,
                "created_at": START,
                "amount_pulled_in_period": pulled,
                "current_period_start_ts": START,
                "expires_at_ts": 0,
            },
        })
    }

    #[test]
    fn rejects_bad_amounts() {
        let mut input = pull_input("50500000", "0", START);
        input["invoice_amount"] = json!("1.5");
        let err = run(&input.to_string()).unwrap_err();
        assert!(err.contains("invoice_amount"));
        assert_eq!(decode_data(DATA).unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn pull_plan_reports_both_shares() {
        let output = run(&pull_input("50500000", "0", START).to_string()).unwrap();
        assert_eq!(output, r#"{"keeper":"500000","merchant":"50000000"}"#);
    }

    #[test]
    fn pull_plan_reports_the_refusal() {
        let err = run(&pull_input("50500000", "50500000", START + 3_599).to_string()).unwrap_err();
        assert!(err.contains("already collected"));
        let output = run(&pull_input("50500000", "50500000", START + 3_600).to_string()).unwrap();
        assert_eq!(output, r#"{"keeper":"500000","merchant":"50000000"}"#);
    }

    #[test]
    fn pull_plan_reports_a_terms_mismatch_from_the_snapshot() {
        let err = run(&pull_input("50000000", "0", START).to_string()).unwrap_err();
        assert!(err.contains("terms do not match"));
    }

    #[test]
    fn pull_cycle_returns_both_transfers() {
        let mut input = pull_input("50500000", "0", START);
        let object = input.as_object_mut().unwrap();
        object.insert("kind".into(), json!("pull_cycle"));
        for field in [
            "subscription_pda",
            "subscription_authority",
            "delegator",
            "delegator_ata",
            "merchant_ata",
            "keeper_ata",
            "caller",
        ] {
            object.insert(field.into(), json!(SYSTEM));
        }
        let output: serde_json::Value =
            serde_json::from_str(&run(&input.to_string()).unwrap()).unwrap();
        assert_eq!(output["merchant"], "50000000");
        assert_eq!(output["keeper"], "500000");
        assert_eq!(output["instructions"].as_array().unwrap().len(), 2);

        input["token_program"] = json!(SYSTEM);
        let err = run(&input.to_string()).unwrap_err();
        assert!(err.contains("token program"));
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
