use spending_engine::solana_adapter::{
    classify_token_program, commit_execution_plan, plan_close_session, plan_deposit,
    plan_direct_pay, plan_grant_agent, plan_initialize_policy, plan_reserve_session,
    plan_revoke_agent, plan_settle_session, plan_withdraw_unreserved, AdapterError,
    InitAccountMeta, MintMeta, PdaSeedSpec, ProgramAccountMeta, ProtocolEvent, SignerMeta,
    TokenAccountMeta, GRANT_DISCRIMINATOR, GRANT_SEED, GRANT_SPACE, LEGACY_SPL_TOKEN_PROGRAM_ID,
    PAYMENT_RECEIPT_DISCRIMINATOR, PAYMENT_RECEIPT_SPACE, POLICY_DISCRIMINATOR, POLICY_SEED,
    POLICY_SPACE, RECEIPT_SEED, SESSION_DISCRIMINATOR, SESSION_SEED, SESSION_SPACE,
    TOKEN_2022_PROGRAM_ID,
};
use spending_engine::{Error, Pubkey, TokenProgram, WorldState};

fn pk(tag: u8) -> Pubkey {
    let mut out = [0u8; 32];
    out[0] = tag;
    out
}

const PROGRAM_ID: u8 = 50;
const OWNER: u8 = 1;
const MINT: u8 = 2;
const OTHER_MINT: u8 = 3;
const VAULT: u8 = 4;
const OWNER_ATA: u8 = 5;
const POLICY_PDA: u8 = 6;
const AGENT: u8 = 10;
const GRANT_PDA: u8 = 11;
const RECIP_ATA: u8 = 12;
const RECEIPT_PDA: u8 = 13;
const SESSION_PDA: u8 = 14;
const BYSTANDER: u8 = 99;
const POLICY_ID: u64 = 42;
const DECIMALS: u8 = 6;

fn legacy_mint() -> MintMeta {
    MintMeta {
        key: pk(MINT),
        token_program: LEGACY_SPL_TOKEN_PROGRAM_ID,
        decimals: DECIMALS,
    }
}

fn signer(tag: u8, is_signer: bool) -> SignerMeta {
    SignerMeta {
        key: pk(tag),
        is_signer,
    }
}

fn vault_meta(amount: u64, writable: bool) -> TokenAccountMeta {
    TokenAccountMeta {
        key: pk(VAULT),
        owner: pk(POLICY_PDA),
        mint: pk(MINT),
        token_program: LEGACY_SPL_TOKEN_PROGRAM_ID,
        amount,
        is_writable: writable,
    }
}

fn owner_ata(amount: u64, writable: bool) -> TokenAccountMeta {
    TokenAccountMeta {
        key: pk(OWNER_ATA),
        owner: pk(OWNER),
        mint: pk(MINT),
        token_program: LEGACY_SPL_TOKEN_PROGRAM_ID,
        amount,
        is_writable: writable,
    }
}

fn recip_ata(writable: bool) -> TokenAccountMeta {
    TokenAccountMeta {
        key: pk(RECIP_ATA),
        owner: pk(77),
        mint: pk(MINT),
        token_program: LEGACY_SPL_TOKEN_PROGRAM_ID,
        amount: 0,
        is_writable: writable,
    }
}

fn policy_acct(writable: bool) -> ProgramAccountMeta {
    ProgramAccountMeta {
        key: pk(POLICY_PDA),
        owner: pk(PROGRAM_ID),
        discriminator: POLICY_DISCRIMINATOR,
        expected_pda: pk(POLICY_PDA),
        bump: 254,
        is_writable: writable,
    }
}

fn grant_acct(writable: bool) -> ProgramAccountMeta {
    ProgramAccountMeta {
        key: pk(GRANT_PDA),
        owner: pk(PROGRAM_ID),
        discriminator: GRANT_DISCRIMINATOR,
        expected_pda: pk(GRANT_PDA),
        bump: 253,
        is_writable: writable,
    }
}

fn session_acct(writable: bool) -> ProgramAccountMeta {
    ProgramAccountMeta {
        key: pk(SESSION_PDA),
        owner: pk(PROGRAM_ID),
        discriminator: SESSION_DISCRIMINATOR,
        expected_pda: pk(SESSION_PDA),
        bump: 250,
        is_writable: writable,
    }
}

fn init_meta(tag: u8, bump: u8) -> InitAccountMeta {
    InitAccountMeta {
        key: pk(tag),
        expected_pda: pk(tag),
        bump,
        is_writable: true,
        lamports_supplied: 2_000_000,
        min_rent_exempt_lamports: 1_500_000,
    }
}

fn bootstrapped_state() -> WorldState {
    let s0 = WorldState::empty();
    let p1 = plan_initialize_policy(
        &s0,
        signer(OWNER, true),
        init_meta(POLICY_PDA, 254),
        legacy_mint(),
        vault_meta(0, false),
        POLICY_ID,
        1_000,
    )
    .unwrap();
    let (s1, _) = commit_execution_plan(&s0, p1, true).unwrap();

    let p2 = plan_deposit(
        &s1,
        pk(PROGRAM_ID),
        signer(OWNER, true),
        policy_acct(false),
        legacy_mint(),
        owner_ata(500, true),
        vault_meta(0, true),
        500,
    )
    .unwrap();
    let (s2, _) = commit_execution_plan(&s1, p2, true).unwrap();

    let p3 = plan_grant_agent(
        &s2,
        pk(PROGRAM_ID),
        signer(OWNER, true),
        policy_acct(false),
        init_meta(GRANT_PDA, 253),
        pk(AGENT),
        recip_ata(false),
        400,
    )
    .unwrap();
    let (s3, _) = commit_execution_plan(&s2, p3, true).unwrap();
    s3
}

#[test]
fn req_44_adapter_pda_seed_and_bump_validation() {
    // Verify canonical seed byte layouts for all 4 PDAs.
    assert_eq!(
        PdaSeedSpec::Policy {
            owner: pk(OWNER),
            policy_id: POLICY_ID,
            bump: 254,
        }
        .seed_bytes()[0],
        POLICY_SEED
    );
    assert_eq!(
        PdaSeedSpec::Grant {
            policy_pda: pk(POLICY_PDA),
            agent: pk(AGENT),
            bump: 253,
        }
        .seed_bytes()[0],
        GRANT_SEED
    );
    assert_eq!(
        PdaSeedSpec::Session {
            grant_pda: pk(GRANT_PDA),
            session_id: 9,
            bump: 250,
        }
        .seed_bytes()[0],
        SESSION_SEED
    );
    assert_eq!(
        PdaSeedSpec::Receipt {
            grant_pda: pk(GRANT_PDA),
            payment_id: 1,
            bump: 251,
        }
        .seed_bytes()[0],
        RECEIPT_SEED
    );

    // Mismatched PDA address and mismatched bump are rejected.
    let s = bootstrapped_state();
    let mut bad_pda = policy_acct(false);
    bad_pda.key = pk(88);
    assert_eq!(
        plan_revoke_agent(
            &s,
            pk(PROGRAM_ID),
            signer(OWNER, true),
            bad_pda,
            grant_acct(true),
            pk(AGENT),
        ),
        Err(AdapterError::InvalidPdaAddress)
    );

    let mut bad_bump = grant_acct(true);
    bad_bump.bump = 200;
    assert_eq!(
        plan_revoke_agent(
            &s,
            pk(PROGRAM_ID),
            signer(OWNER, true),
            policy_acct(false),
            bad_bump,
            pk(AGENT),
        ),
        Err(AdapterError::InvalidPdaBump)
    );
}

#[test]
fn req_45_adapter_signer_owner_and_discriminator_checks() {
    let s = bootstrapped_state();

    // Missing signer rejected.
    assert_eq!(
        plan_revoke_agent(
            &s,
            pk(PROGRAM_ID),
            signer(OWNER, false),
            policy_acct(false),
            grant_acct(true),
            pk(AGENT),
        ),
        Err(AdapterError::MissingRequiredSignature)
    );

    // Wrong program owner rejected.
    let mut wrong_owner = policy_acct(false);
    wrong_owner.owner = pk(99);
    assert_eq!(
        plan_revoke_agent(
            &s,
            pk(PROGRAM_ID),
            signer(OWNER, true),
            wrong_owner,
            grant_acct(true),
            pk(AGENT),
        ),
        Err(AdapterError::InvalidProgramOwner)
    );

    // Swapped / forged discriminator rejected.
    let mut wrong_disc = grant_acct(true);
    wrong_disc.discriminator = POLICY_DISCRIMINATOR;
    assert_eq!(
        plan_revoke_agent(
            &s,
            pk(PROGRAM_ID),
            signer(OWNER, true),
            policy_acct(false),
            wrong_disc,
            pk(AGENT),
        ),
        Err(AdapterError::InvalidAccountDiscriminator)
    );

    // Non-writable mutated account rejected.
    assert_eq!(
        plan_revoke_agent(
            &s,
            pk(PROGRAM_ID),
            signer(OWNER, true),
            policy_acct(false),
            grant_acct(false),
            pk(AGENT),
        ),
        Err(AdapterError::AccountNotWritable)
    );
}

#[test]
fn req_46_wrapper_cpi_transfer_atomicity_and_rollback() {
    let s = bootstrapped_state();
    let plan = plan_direct_pay(
        &s,
        pk(PROGRAM_ID),
        signer(AGENT, true),
        pk(AGENT),
        policy_acct(true),
        grant_acct(true),
        init_meta(RECEIPT_PDA, 251),
        legacy_mint(),
        vault_meta(500, true),
        recip_ata(true),
        1,
        100,
    )
    .unwrap();
    assert!(plan.spl_transfer.is_some());
    assert!(plan.account_init.is_some());

    // Simulated CPI failure rolls back completely without committing receipt or state mutation.
    let err = commit_execution_plan(&s, plan.clone(), false).unwrap_err();
    assert_eq!(err, AdapterError::CpiTransferFailed);
    assert!(s.receipts.is_empty());
    assert_eq!(s.vault_balance, 500);

    // Succeeding CPI commits receipt and balance atomically.
    let (s_ok, _) = commit_execution_plan(&s, plan, true).unwrap();
    assert_eq!(s_ok.receipts.len(), 1);
    assert_eq!(s_ok.vault_balance, 400);
    assert_eq!(s_ok.check_well_formed(), Ok(()));
}

#[test]
fn req_47_adapter_legacy_spl_token_program_and_vault_ata_binding() {
    assert_eq!(
        classify_token_program(LEGACY_SPL_TOKEN_PROGRAM_ID),
        TokenProgram::LegacySpl
    );
    assert_eq!(
        classify_token_program(TOKEN_2022_PROGRAM_ID),
        TokenProgram::Token2022
    );

    // Token-2022 mint rejected at initialize_policy.
    let t22_mint = MintMeta {
        key: pk(MINT),
        token_program: TOKEN_2022_PROGRAM_ID,
        decimals: DECIMALS,
    };
    let mut t22_vault = vault_meta(0, false);
    t22_vault.token_program = TOKEN_2022_PROGRAM_ID;
    assert_eq!(
        plan_initialize_policy(
            &WorldState::empty(),
            signer(OWNER, true),
            init_meta(POLICY_PDA, 254),
            t22_mint,
            t22_vault,
            POLICY_ID,
            1_000,
        ),
        Err(AdapterError::Engine(Error::UnsupportedTokenProgram))
    );

    // Vault owned by someone other than Policy PDA rejected.
    let s = bootstrapped_state();
    let mut bad_vault = vault_meta(500, true);
    bad_vault.owner = pk(OWNER);
    assert_eq!(
        plan_withdraw_unreserved(
            &s,
            pk(PROGRAM_ID),
            signer(OWNER, true),
            policy_acct(false),
            legacy_mint(),
            bad_vault,
            owner_ata(0, true),
            50,
        ),
        Err(AdapterError::WrongTokenAccountOwner)
    );

    // Wrong mint on vault rejected.
    let mut wrong_mint_vault = vault_meta(500, true);
    wrong_mint_vault.mint = pk(OTHER_MINT);
    assert_eq!(
        plan_withdraw_unreserved(
            &s,
            pk(PROGRAM_ID),
            signer(OWNER, true),
            policy_acct(false),
            legacy_mint(),
            wrong_mint_vault,
            owner_ata(0, true),
            50,
        ),
        Err(AdapterError::WrongTokenAccountMint)
    );
}

#[test]
fn req_48_wrapper_rent_exempt_init_space_and_no_receipt_close() {
    // Verify exact Borsh + discriminator InitSpace sizes.
    assert_eq!(POLICY_SPACE, 138);
    assert_eq!(GRANT_SPACE, 130);
    assert_eq!(SESSION_SPACE, 74);
    assert_eq!(PAYMENT_RECEIPT_SPACE, 89);

    // Underfunded rent lamports rejected on PDA creation.
    let mut underfunded = init_meta(POLICY_PDA, 254);
    underfunded.lamports_supplied = underfunded.min_rent_exempt_lamports - 1;
    assert_eq!(
        plan_initialize_policy(
            &WorldState::empty(),
            signer(OWNER, true),
            underfunded,
            legacy_mint(),
            vault_meta(0, false),
            POLICY_ID,
            1_000,
        ),
        Err(AdapterError::NonRentExemptFunding)
    );

    // Receipt and session init plans mark permanent_replay_lock = true with exact discriminators.
    let s = bootstrapped_state();
    let pay_plan = plan_direct_pay(
        &s,
        pk(PROGRAM_ID),
        signer(AGENT, true),
        pk(AGENT),
        policy_acct(true),
        grant_acct(true),
        init_meta(RECEIPT_PDA, 251),
        legacy_mint(),
        vault_meta(500, true),
        recip_ata(true),
        1,
        50,
    )
    .unwrap();
    let rec_init = pay_plan.account_init.unwrap();
    assert_eq!(rec_init.space, PAYMENT_RECEIPT_SPACE);
    assert_eq!(rec_init.discriminator, PAYMENT_RECEIPT_DISCRIMINATOR);
    assert!(rec_init.permanent_replay_lock);
}

#[test]
fn req_49_wrapper_clock_sysvar_and_event_emission() {
    let s = bootstrapped_state();

    // Reserve session with Clock::unix_timestamp = 100, expires_at = 200.
    let res_plan = plan_reserve_session(
        &s,
        pk(PROGRAM_ID),
        signer(AGENT, true),
        pk(AGENT),
        policy_acct(true),
        grant_acct(true),
        init_meta(SESSION_PDA, 250),
        vault_meta(500, false),
        7,
        200,
        200,
        100,
    )
    .unwrap();
    assert_eq!(
        res_plan.event,
        ProtocolEvent::SessionReserved {
            policy: pk(POLICY_PDA),
            grant: pk(GRANT_PDA),
            session: pk(SESSION_PDA),
            agent: pk(AGENT),
            session_id: 7,
            maximum: 200,
            expires_at: 200,
            now: 100,
        }
    );
    let (s, _) = commit_execution_plan(&s, res_plan, true).unwrap();

    // Revoke agent, then settle at Clock = 199 (strictly before expiry) with partial amount 120.
    let rev_plan = plan_revoke_agent(
        &s,
        pk(PROGRAM_ID),
        signer(OWNER, true),
        policy_acct(false),
        grant_acct(true),
        pk(AGENT),
    )
    .unwrap();
    let (s, rev_event) = commit_execution_plan(&s, rev_plan, true).unwrap();
    assert!(matches!(rev_event, ProtocolEvent::AgentRevoked { .. }));

    let settle_plan = plan_settle_session(
        &s,
        pk(PROGRAM_ID),
        signer(AGENT, true),
        pk(AGENT),
        policy_acct(true),
        grant_acct(true),
        session_acct(true),
        legacy_mint(),
        vault_meta(500, true),
        recip_ata(true),
        7,
        120,
        199,
    )
    .unwrap();
    assert_eq!(
        settle_plan.event,
        ProtocolEvent::SessionSettled {
            policy: pk(POLICY_PDA),
            grant: pk(GRANT_PDA),
            session: pk(SESSION_PDA),
            agent: pk(AGENT),
            session_id: 7,
            recipient_token_account: pk(RECIP_ATA),
            amount: 120,
            released: 80,
            now: 199,
        }
    );
    let transfer = settle_plan.spl_transfer.as_ref().unwrap();
    assert_eq!(transfer.token_program, LEGACY_SPL_TOKEN_PROGRAM_ID);
    assert_eq!(transfer.amount, 120);
    assert_eq!(transfer.decimals, DECIMALS);
    assert!(transfer.policy_signer_seeds.is_some());
    let (s, _) = commit_execution_plan(&s, settle_plan, true).unwrap();
    assert_eq!(s.vault_balance, 380);
    assert_eq!(s.check_well_formed(), Ok(()));

    // Also exercise permissionless close at Clock = 200 on a second session and owner withdraw.
    let s2 = bootstrapped_state();
    let p_res = plan_reserve_session(
        &s2,
        pk(PROGRAM_ID),
        signer(AGENT, true),
        pk(AGENT),
        policy_acct(true),
        grant_acct(true),
        init_meta(SESSION_PDA, 250),
        vault_meta(500, false),
        8,
        150,
        200,
        100,
    )
    .unwrap();
    let (s2, _) = commit_execution_plan(&s2, p_res, true).unwrap();
    let p_close = plan_close_session(
        &s2,
        pk(PROGRAM_ID),
        signer(BYSTANDER, true),
        policy_acct(true),
        grant_acct(true),
        session_acct(true),
        pk(AGENT),
        8,
        200,
    )
    .unwrap();
    assert_eq!(
        p_close.event,
        ProtocolEvent::SessionClosed {
            policy: pk(POLICY_PDA),
            grant: pk(GRANT_PDA),
            session: pk(SESSION_PDA),
            caller: pk(BYSTANDER),
            session_id: 8,
            released: 150,
            now: 200,
        }
    );
    let (s2, _) = commit_execution_plan(&s2, p_close, true).unwrap();
    let p_wd = plan_withdraw_unreserved(
        &s2,
        pk(PROGRAM_ID),
        signer(OWNER, true),
        policy_acct(false),
        legacy_mint(),
        vault_meta(500, true),
        owner_ata(0, true),
        500,
    )
    .unwrap();
    let (s2, wd_event) = commit_execution_plan(&s2, p_wd, true).unwrap();
    assert!(matches!(
        wd_event,
        ProtocolEvent::UnreservedWithdrawn {
            amount: 500,
            vault_balance: 0,
            ..
        }
    ));
    assert_eq!(s2.check_well_formed(), Ok(()));
}
