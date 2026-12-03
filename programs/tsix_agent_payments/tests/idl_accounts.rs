//! Emits IDL entries for the program's accounts.
//!
//! Anchor only lists an account type in the IDL when an instruction declares it
//! as `Account<T>`. Both PDAs here are `UncheckedAccount` so refusals can return
//! the spec's named errors, which leaves them out. `tools/scripts/gen.mjs` runs
//! this test and merges the output into the IDL before Codama renders clients,
//! so the layouts come from the Rust structs themselves.

#![cfg(feature = "idl-build")]

use anchor_lang::{
    idl::{
        serde_json::{self, json},
        IdlBuild,
    },
    Discriminator,
};
use tsix_agent_payments::{AgentRegistration, PaymentReceipt};

pub const BEGIN: &str = "--- TSIX ACCOUNT IDL BEGIN ---";
pub const END: &str = "--- TSIX ACCOUNT IDL END ---";

fn entry<T: IdlBuild + Discriminator>() -> (serde_json::Value, serde_json::Value) {
    let mut ty = T::create_type().expect("#[account] types implement IdlBuild");
    ty.name = ty.name.rsplit("::").next().unwrap_or_default().to_string();
    let account = json!({ "name": ty.name, "discriminator": T::DISCRIMINATOR });
    (
        account,
        serde_json::to_value(&ty).expect("IdlTypeDef serializes"),
    )
}

#[test]
fn print_account_idl() {
    let (registration, registration_ty) = entry::<AgentRegistration>();
    let (receipt, receipt_ty) = entry::<PaymentReceipt>();
    let out = json!({
        "accounts": [registration, receipt],
        "types": [registration_ty, receipt_ty],
    });
    println!(
        "{BEGIN}\n{}\n{END}",
        serde_json::to_string_pretty(&out).unwrap()
    );
}
