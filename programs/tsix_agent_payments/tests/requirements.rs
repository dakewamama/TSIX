//! One test per capstone requirement (spec REQ-01 to REQ-17). REQ-18 lives in
//! `req_18_fuzz.rs`. Each test changes one condition of the spec fixture.

mod common;

use {
    common::*,
    solana_signer::Signer,
    tsix_agent_payments::{error::ErrorCode, TEST_MINT},
};

const MISSING_SIGNATURE: &str = "MissingRequiredSignature";

// ---------- IX-01 register_agent ----------

#[test]
fn req_01_registration_requires_owner_signature() {
    let mut fx = Fixture::unregistered();
    let (owner, agent) = (fx.owner.pubkey(), fx.agent.insecure_clone());

    let mut ix = Fixture::register_ix(owner, agent.pubkey());
    ix.accounts[0].is_signer = false;
    assert_refused(fx.send(ix, &[&agent]), MISSING_SIGNATURE);

    assert!(fx
        .registration(&Fixture::registration_address(&owner, &agent.pubkey()))
        .is_none());
}

#[test]
fn req_02_registration_records_agent_for_owner() {
    let mut fx = Fixture::unregistered();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.pubkey());

    fx.register(&owner, agent).unwrap();

    let record = fx
        .registration(&Fixture::registration_address(&owner.pubkey(), &agent))
        .unwrap();
    assert_eq!(record.owner, owner.pubkey());
    assert_eq!(record.agent, agent);
}

#[test]
fn req_03_refuses_owner_as_own_agent() {
    let mut fx = Fixture::unregistered();
    let owner = fx.owner.insecure_clone();

    assert_refused(
        fx.register(&owner, owner.pubkey()),
        &custom(ErrorCode::OwnerCannotBeAgent),
    );
    assert!(fx
        .registration(&Fixture::registration_address(
            &owner.pubkey(),
            &owner.pubkey()
        ))
        .is_none());
}

#[test]
fn req_04_refuses_duplicate_registration() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.pubkey());

    assert_refused(
        fx.register(&owner, agent),
        &custom(ErrorCode::AgentAlreadyRegistered),
    );
}

#[test]
fn ix_01_registers_into_prefunded_pda() {
    let mut fx = Fixture::unregistered();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.pubkey());
    let address = Fixture::registration_address(&owner.pubkey(), &agent);
    let prefund = fx.svm.minimum_balance_for_rent_exemption(0);
    fx.svm.airdrop(&address, prefund).unwrap();

    fx.register(&owner, agent).unwrap();

    assert!(fx.registration(&address).is_some());
    let space = fx.svm.get_account(&address).unwrap().data.len();
    assert_eq!(
        fx.lamports(&address),
        fx.svm.minimum_balance_for_rent_exemption(space)
    );
}

// ---------- IX-02 execute_payment ----------

#[test]
fn req_05_payment_requires_owner_signature() {
    let mut fx = Fixture::new();
    let (agent, p) = (fx.agent.insecure_clone(), fx.payment());

    assert_refused(fx.pay(&p, &[&agent]), MISSING_SIGNATURE);
    assert_eq!(fx.balance(fx.source), SOURCE_START);
}

#[test]
fn req_06_payment_requires_agent_signature() {
    let mut fx = Fixture::new();
    let (owner, p) = (fx.owner.insecure_clone(), fx.payment());

    assert_refused(fx.pay(&p, &[&owner]), MISSING_SIGNATURE);
    assert_eq!(fx.balance(fx.source), SOURCE_START);
}

#[test]
fn req_07_refuses_agent_registered_only_for_another_owner() {
    let mut fx = Fixture::new();
    let owner = fx.owner.insecure_clone();
    let other_owner = fx.new_funded_keypair();
    let agent_b = fx.new_funded_keypair();
    fx.register(&other_owner, agent_b.pubkey()).unwrap();

    let mut p = fx.payment();
    p.agent = agent_b.pubkey();
    p.registration = Fixture::registration_address(&owner.pubkey(), &agent_b.pubkey());
    assert_refused(
        fx.pay(&p, &[&owner, &agent_b]),
        &custom(ErrorCode::AgentNotRegistered),
    );

    p.registration = Fixture::registration_address(&other_owner.pubkey(), &agent_b.pubkey());
    assert_refused(
        fx.pay(&p, &[&owner, &agent_b]),
        &custom(ErrorCode::AgentNotRegistered),
    );

    assert_eq!(fx.balance(fx.source), SOURCE_START);
}

#[test]
fn req_08_refuses_zero_amount() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let mut p = fx.payment();
    p.amount = 0;

    assert_refused(
        fx.pay(&p, &[&owner, &agent]),
        &custom(ErrorCode::ZeroAmount),
    );
    assert_eq!(fx.balance(fx.source), SOURCE_START);
}

#[test]
fn req_09_refuses_payment_at_expiry() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let mut p = fx.payment();
    p.expires_at = fx.now();

    assert_refused(
        fx.pay(&p, &[&owner, &agent]),
        &custom(ErrorCode::PaymentExpired),
    );
    assert_eq!(fx.balance(fx.source), SOURCE_START);
}

#[test]
fn req_10_refuses_reused_payment_id() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let p = fx.payment();
    fx.pay(&p, &[&owner, &agent]).unwrap();

    let agent_b = fx.new_funded_keypair();
    fx.register(&owner, agent_b.pubkey()).unwrap();
    let mut replay = fx.payment();
    replay.agent = agent_b.pubkey();
    replay.registration = Fixture::registration_address(&owner.pubkey(), &agent_b.pubkey());

    assert_refused(
        fx.pay(&replay, &[&owner, &agent_b]),
        &custom(ErrorCode::PaymentAlreadyCompleted),
    );
    assert_eq!(fx.balance(fx.source), SOURCE_START - PAYMENT_AMOUNT);
    assert_eq!(fx.balance(fx.destination), PAYMENT_AMOUNT);
}

#[test]
fn req_11_refuses_other_mint() {
    let mut fx = Fixture::new();
    let (owner, agent, merchant) = (
        fx.owner.pubkey(),
        fx.agent.insecure_clone(),
        fx.merchant.pubkey(),
    );
    let other_mint = solana_keypair::Keypair::new().pubkey();
    assert_ne!(other_mint, TEST_MINT);
    fx.create_mint(other_mint);

    let mut p = fx.payment();
    p.mint = other_mint;
    p.source = fx.create_token_account(other_mint, owner, SOURCE_START);
    p.destination = fx.create_token_account(other_mint, merchant, 0);
    let owner_kp = fx.owner.insecure_clone();

    assert_refused(
        fx.pay(&p, &[&owner_kp, &agent]),
        &custom(ErrorCode::UnsupportedMint),
    );
    assert_eq!(fx.balance(p.source), SOURCE_START);
}

#[test]
fn req_12_refuses_source_owned_by_third_party() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let third_party = fx.new_funded_keypair();
    let mut p = fx.payment();
    p.source = fx.create_token_account(TEST_MINT, third_party.pubkey(), SOURCE_START);

    assert_refused(
        fx.pay(&p, &[&owner, &agent]),
        &custom(ErrorCode::WrongSourceOwner),
    );
    assert_eq!(fx.balance(p.source), SOURCE_START);
}

#[test]
fn req_13_refuses_destination_not_owned_by_merchant() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let third_party = fx.new_funded_keypair();
    let mut p = fx.payment();
    p.destination = fx.create_token_account(TEST_MINT, third_party.pubkey(), 0);

    assert_refused(
        fx.pay(&p, &[&owner, &agent]),
        &custom(ErrorCode::WrongDestinationOwner),
    );
    assert_eq!(fx.balance(fx.source), SOURCE_START);
}

#[test]
fn req_14_refuses_owner_as_merchant() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let mut p = fx.payment();
    p.merchant = owner.pubkey();
    p.destination = fx.create_token_account(TEST_MINT, owner.pubkey(), 0);

    assert_refused(
        fx.pay(&p, &[&owner, &agent]),
        &custom(ErrorCode::SelfPayment),
    );
    assert_eq!(fx.balance(fx.source), SOURCE_START);
}

#[test]
fn req_15_refuses_insufficient_source_balance() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let mut p = fx.payment();
    p.source = fx.create_token_account(TEST_MINT, owner.pubkey(), PAYMENT_AMOUNT - 1);

    assert_refused(
        fx.pay(&p, &[&owner, &agent]),
        &custom(ErrorCode::InsufficientSourceBalance),
    );
    assert_eq!(fx.balance(p.source), PAYMENT_AMOUNT - 1);
}

#[test]
fn req_16_transfers_exact_amount_to_merchant() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let p = fx.payment();

    fx.pay(&p, &[&owner, &agent]).unwrap();

    assert_eq!(fx.balance(fx.source), SOURCE_START - PAYMENT_AMOUNT);
    assert_eq!(fx.balance(fx.destination), PAYMENT_AMOUNT);
}

#[test]
fn req_17_receipt_records_signed_terms() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let p = fx.payment();

    fx.pay(&p, &[&owner, &agent]).unwrap();

    let receipt = fx
        .receipt(&Fixture::receipt_address(&p.owner, &p.payment_id))
        .unwrap();
    assert_eq!(receipt.owner, p.owner);
    assert_eq!(receipt.agent, p.agent);
    assert_eq!(receipt.merchant, p.merchant);
    assert_eq!(receipt.mint, p.mint);
    assert_eq!(receipt.source, p.source);
    assert_eq!(receipt.destination, p.destination);
    assert_eq!(receipt.payment_id, p.payment_id);
    assert_eq!(receipt.amount, p.amount);
    assert_eq!(receipt.expires_at, p.expires_at);
}

#[test]
fn ix_02_creates_receipt_in_prefunded_pda() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let p = fx.payment();
    let prefund = fx.svm.minimum_balance_for_rent_exemption(0);
    fx.svm
        .airdrop(&Fixture::receipt_address(&p.owner, &p.payment_id), prefund)
        .unwrap();

    fx.pay(&p, &[&owner, &agent]).unwrap();

    assert!(fx
        .receipt(&Fixture::receipt_address(&p.owner, &p.payment_id))
        .is_some());
    assert_eq!(fx.balance(fx.destination), PAYMENT_AMOUNT);
}

#[test]
fn ix_02_failed_transfer_leaves_no_receipt() {
    let mut fx = Fixture::new();
    let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.insecure_clone());
    let p = fx.payment();
    fx.freeze(fx.source);

    assert!(fx.pay(&p, &[&owner, &agent]).is_err());

    assert!(fx
        .receipt(&Fixture::receipt_address(&p.owner, &p.payment_id))
        .is_none());
    assert_eq!(fx.balance(fx.source), SOURCE_START);
}
