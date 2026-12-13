use spending_engine::{
    checked_add, checked_sub, close_session, deposit, direct_pay, grant_agent, initialize_policy,
    reserve_session, revoke_agent, settle_session, step, stray_deposit, withdraw_unreserved, Error,
    GrantKey, Instruction, PolicyKey, Pubkey, ReceiptKey, SessionKey, SessionStatus, TokenProgram,
    WorldState, POLICY_VERSION,
};

fn pk(tag: u8) -> Pubkey {
    let mut out = [0u8; 32];
    out[0] = tag;
    out
}

const OWNER: u8 = 1;
const MINT: u8 = 2;
const OTHER_MINT: u8 = 3;
const VAULT: u8 = 4;
const AGENT_A: u8 = 10;
const AGENT_B: u8 = 11;
const RECIP_A: u8 = 20;
const RECIP_B: u8 = 21;
const ATTACKER: u8 = 99;
const POLICY_ID: u64 = 7;

fn initialized_state(lifetime_limit: u64, initial_deposit: u64) -> WorldState {
    let s0 = WorldState::empty();
    let s1 = initialize_policy(
        &s0,
        pk(OWNER),
        POLICY_ID,
        pk(MINT),
        pk(VAULT),
        lifetime_limit,
        TokenProgram::LegacySpl,
        254,
    )
    .expect("initialize_policy");
    assert_eq!(s1.check_well_formed(), Ok(()));
    if initial_deposit > 0 {
        let s2 = deposit(
            &s1,
            pk(OWNER),
            pk(MINT),
            initial_deposit,
            TokenProgram::LegacySpl,
        )
        .expect("deposit");
        assert_eq!(s2.check_well_formed(), Ok(()));
        s2
    } else {
        s1
    }
}

fn state_with_agent(lifetime_limit: u64, initial_deposit: u64, grant_limit: u64) -> WorldState {
    let s = initialized_state(lifetime_limit, initial_deposit);
    let s = grant_agent(
        &s,
        pk(OWNER),
        pk(AGENT_A),
        pk(RECIP_A),
        pk(MINT),
        TokenProgram::LegacySpl,
        grant_limit,
        253,
    )
    .expect("grant_agent");
    assert_eq!(s.check_well_formed(), Ok(()));
    s
}

#[test]
fn req_01_initialize_policy_unique_and_non_reinitializable() {
    let s = initialized_state(1000, 0);
    let err = initialize_policy(
        &s,
        pk(OWNER),
        POLICY_ID + 1,
        pk(MINT),
        pk(VAULT),
        500,
        TokenProgram::LegacySpl,
        250,
    )
    .unwrap_err();
    assert_eq!(err, Error::PolicyAlreadyInitialized);

    let mut dirty = WorldState::empty();
    dirty.vault_balance = 10;
    let err = initialize_policy(
        &dirty,
        pk(OWNER),
        POLICY_ID,
        pk(MINT),
        pk(VAULT),
        1000,
        TokenProgram::LegacySpl,
        254,
    )
    .unwrap_err();
    assert_eq!(err, Error::InvalidInitialState);
}

#[test]
fn req_02_policy_lifetime_limit_positive_and_immutable() {
    let err = initialize_policy(
        &WorldState::empty(),
        pk(OWNER),
        POLICY_ID,
        pk(MINT),
        pk(VAULT),
        0,
        TokenProgram::LegacySpl,
        254,
    )
    .unwrap_err();
    assert_eq!(err, Error::InvalidLimit);

    let s = state_with_agent(1000, 1000, 500);
    let s = direct_pay(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        100,
        TokenProgram::LegacySpl,
        250,
    )
    .unwrap();
    let s = stray_deposit(&s, 5000).unwrap();
    let s = deposit(&s, pk(OWNER), pk(MINT), 5000, TokenProgram::LegacySpl).unwrap();
    assert_eq!(s.policy.as_ref().unwrap().lifetime_limit, 1000);
    assert_eq!(s.check_well_formed(), Ok(()));
}

#[test]
fn req_03_policy_initial_counters_zero_and_version_one() {
    let empty = WorldState::empty();
    assert_eq!(empty.check_well_formed(), Ok(()));
    assert_eq!(
        deposit(&empty, pk(OWNER), pk(MINT), 10, TokenProgram::LegacySpl),
        Err(Error::PolicyNotInitialized)
    );
    assert_eq!(stray_deposit(&empty, 10), Err(Error::PolicyNotInitialized));

    let s = initialized_state(500, 0);
    let p = s.policy.as_ref().unwrap();
    assert_eq!(p.spent, 0);
    assert_eq!(p.reserved, 0);
    assert_eq!(p.version, POLICY_VERSION);
    assert_eq!(s.vault_balance, 0);
    assert!(s.grants.is_empty());
    assert!(s.sessions.is_empty());
    assert!(s.receipts.is_empty());
}

#[test]
fn req_04_initialize_policy_rejects_token_2022() {
    for tp in [TokenProgram::Token2022, TokenProgram::Other(pk(77))] {
        let err = initialize_policy(
            &WorldState::empty(),
            pk(OWNER),
            POLICY_ID,
            pk(MINT),
            pk(VAULT),
            1000,
            tp,
            254,
        )
        .unwrap_err();
        assert_eq!(err, Error::UnsupportedTokenProgram);
    }
}

#[test]
fn req_05_policy_mint_bound_across_all_token_ops() {
    let s = state_with_agent(1000, 500, 400);
    let s_res = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 100, 200, 100, 240).unwrap();

    assert_eq!(
        deposit(&s, pk(OWNER), pk(OTHER_MINT), 10, TokenProgram::LegacySpl),
        Err(Error::InvalidMint)
    );
    assert_eq!(
        grant_agent(
            &s,
            pk(OWNER),
            pk(AGENT_B),
            pk(RECIP_B),
            pk(OTHER_MINT),
            TokenProgram::LegacySpl,
            100,
            252
        ),
        Err(Error::InvalidMint)
    );
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(OTHER_MINT),
            pk(RECIP_A),
            10,
            TokenProgram::LegacySpl,
            249
        ),
        Err(Error::InvalidMint)
    );
    assert_eq!(
        settle_session(
            &s_res,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(OTHER_MINT),
            pk(RECIP_A),
            50,
            150,
            TokenProgram::LegacySpl
        ),
        Err(Error::InvalidMint)
    );
    assert_eq!(
        withdraw_unreserved(&s, pk(OWNER), pk(OTHER_MINT), 10, TokenProgram::LegacySpl),
        Err(Error::InvalidMint)
    );
}

#[test]
fn req_06_deposit_requires_policy_owner() {
    let s = initialized_state(1000, 0);
    assert_eq!(
        deposit(&s, pk(ATTACKER), pk(MINT), 100, TokenProgram::LegacySpl),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        deposit(&s, pk(AGENT_A), pk(MINT), 100, TokenProgram::LegacySpl),
        Err(Error::Unauthorized)
    );
}

#[test]
fn req_07_deposit_rejects_zero_and_u64_overflow() {
    let s = initialized_state(1000, 0);
    assert_eq!(
        deposit(&s, pk(OWNER), pk(MINT), 0, TokenProgram::LegacySpl),
        Err(Error::InvalidAmount)
    );
    let s = deposit(&s, pk(OWNER), pk(MINT), u64::MAX, TokenProgram::LegacySpl).unwrap();
    assert_eq!(
        deposit(&s, pk(OWNER), pk(MINT), 1, TokenProgram::LegacySpl),
        Err(Error::ArithmeticOverflow)
    );
    assert_eq!(s.check_well_formed(), Ok(()));
}

#[test]
fn req_08_deposit_enforces_legacy_spl_and_policy_mint() {
    let s = initialized_state(1000, 0);
    assert_eq!(
        deposit(&s, pk(OWNER), pk(MINT), 50, TokenProgram::Token2022),
        Err(Error::UnsupportedTokenProgram)
    );
    assert_eq!(
        deposit(&s, pk(OWNER), pk(OTHER_MINT), 50, TokenProgram::LegacySpl),
        Err(Error::InvalidMint)
    );
}

#[test]
fn req_09_deposit_credits_vault_without_mutating_caps() {
    let s = state_with_agent(1000, 200, 400);
    let s2 = deposit(&s, pk(OWNER), pk(MINT), 350, TokenProgram::LegacySpl).unwrap();
    assert_eq!(s2.vault_balance, 550);
    assert_eq!(s2.policy, s.policy);
    assert_eq!(s2.grants, s.grants);
    assert_eq!(s2.check_well_formed(), Ok(()));
}

#[test]
fn req_10_grant_agent_requires_policy_owner() {
    let s = initialized_state(1000, 0);
    assert_eq!(
        grant_agent(
            &s,
            pk(ATTACKER),
            pk(AGENT_A),
            pk(RECIP_A),
            pk(MINT),
            TokenProgram::LegacySpl,
            100,
            253
        ),
        Err(Error::Unauthorized)
    );
}

#[test]
fn req_11_grant_agent_rejects_duplicate_agent() {
    let s = state_with_agent(1000, 0, 500);
    assert_eq!(
        grant_agent(
            &s,
            pk(OWNER),
            pk(AGENT_A),
            pk(RECIP_B),
            pk(MINT),
            TokenProgram::LegacySpl,
            200,
            252
        ),
        Err(Error::GrantAlreadyExists)
    );
}

#[test]
fn req_12_grant_limit_positive_and_starts_active() {
    let s = initialized_state(1000, 0);
    assert_eq!(
        grant_agent(
            &s,
            pk(OWNER),
            pk(AGENT_A),
            pk(RECIP_A),
            pk(MINT),
            TokenProgram::LegacySpl,
            0,
            253
        ),
        Err(Error::InvalidLimit)
    );
    let s = state_with_agent(1000, 0, 250);
    let gk = GrantKey {
        policy: PolicyKey {
            owner: pk(OWNER),
            policy_id: POLICY_ID,
        },
        agent: pk(AGENT_A),
    };
    let g = s.find_grant(&gk).unwrap();
    assert_eq!(g.lifetime_limit, 250);
    assert_eq!(g.spent, 0);
    assert_eq!(g.reserved, 0);
    assert!(g.active);
}

#[test]
fn req_13_grant_pins_valid_non_vault_recipient() {
    let s = initialized_state(1000, 0);
    assert_eq!(
        grant_agent(
            &s,
            pk(OWNER),
            pk(AGENT_A),
            pk(VAULT),
            pk(MINT),
            TokenProgram::LegacySpl,
            100,
            253
        ),
        Err(Error::InvalidRecipient)
    );
    assert_eq!(
        grant_agent(
            &s,
            pk(OWNER),
            pk(AGENT_A),
            pk(RECIP_A),
            pk(MINT),
            TokenProgram::Token2022,
            100,
            253
        ),
        Err(Error::UnsupportedTokenProgram)
    );
    assert_eq!(
        grant_agent(
            &s,
            pk(OWNER),
            pk(AGENT_A),
            pk(RECIP_A),
            pk(OTHER_MINT),
            TokenProgram::LegacySpl,
            100,
            253
        ),
        Err(Error::InvalidMint)
    );
}

#[test]
fn req_14_oversubscribed_grants_share_org_cap() {
    let s = state_with_agent(1000, 2000, 800);
    let s = grant_agent(
        &s,
        pk(OWNER),
        pk(AGENT_B),
        pk(RECIP_B),
        pk(MINT),
        TokenProgram::LegacySpl,
        800,
        252,
    )
    .unwrap();
    let s = direct_pay(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        700,
        TokenProgram::LegacySpl,
        250,
    )
    .unwrap();
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_B),
            pk(AGENT_B),
            1,
            pk(MINT),
            pk(RECIP_B),
            301,
            TokenProgram::LegacySpl,
            249
        ),
        Err(Error::OrgLimitExceeded)
    );
    let s = direct_pay(
        &s,
        pk(AGENT_B),
        pk(AGENT_B),
        1,
        pk(MINT),
        pk(RECIP_B),
        300,
        TokenProgram::LegacySpl,
        249,
    )
    .unwrap();
    assert_eq!(s.policy.as_ref().unwrap().spent, 1000);
    assert_eq!(s.check_well_formed(), Ok(()));
}

#[test]
fn req_15_direct_pay_requires_grant_agent_signer() {
    let s = state_with_agent(1000, 500, 400);
    assert_eq!(
        direct_pay(
            &s,
            pk(ATTACKER),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            10,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_B),
            pk(AGENT_B),
            1,
            pk(MINT),
            pk(RECIP_B),
            10,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::GrantNotFound)
    );
}

#[test]
fn req_16_direct_pay_checks_grant_active_before_receipt_replay() {
    let s = state_with_agent(1000, 500, 400);
    let s = direct_pay(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        9,
        pk(MINT),
        pk(RECIP_A),
        50,
        TokenProgram::LegacySpl,
        250,
    )
    .unwrap();
    let s = revoke_agent(&s, pk(OWNER), pk(AGENT_A)).unwrap();
    // Replaying payment_id 9 on a revoked grant must return GrantInactive, not PaymentIdAlreadyUsed.
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            9,
            pk(MINT),
            pk(RECIP_A),
            50,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::GrantInactive)
    );
    // Fresh payment_id on a revoked grant also returns GrantInactive.
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            10,
            pk(MINT),
            pk(RECIP_A),
            50,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::GrantInactive)
    );
}

#[test]
fn req_17_direct_pay_enforces_pinned_recipient_mint_and_spl() {
    let s = state_with_agent(1000, 500, 400);
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_B),
            10,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::InvalidRecipient)
    );
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(OTHER_MINT),
            pk(RECIP_A),
            10,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::InvalidMint)
    );
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            10,
            TokenProgram::Token2022,
            250
        ),
        Err(Error::UnsupportedTokenProgram)
    );
}

#[test]
fn req_18_direct_pay_positive_amount_and_receipt_replay_lock() {
    let s = state_with_agent(1000, 500, 400);
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            0,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::InvalidAmount)
    );
    let s = direct_pay(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        25,
        TokenProgram::LegacySpl,
        250,
    )
    .unwrap();
    let rk = ReceiptKey {
        grant: GrantKey {
            policy: PolicyKey {
                owner: pk(OWNER),
                policy_id: POLICY_ID,
            },
            agent: pk(AGENT_A),
        },
        payment_id: 1,
    };
    assert_eq!(s.find_receipt(&rk).unwrap().amount, 25);
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            25,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::PaymentIdAlreadyUsed)
    );
}

#[test]
fn req_19_direct_pay_enforces_org_lifetime_cap() {
    let s = state_with_agent(100, 500, 200);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 60, 200, 100, 240).unwrap();
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            41,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::OrgLimitExceeded)
    );
    let s = direct_pay(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        40,
        TokenProgram::LegacySpl,
        250,
    )
    .unwrap();
    assert_eq!(s.policy.as_ref().unwrap().spent, 40);
    assert_eq!(s.policy.as_ref().unwrap().reserved, 60);
    assert_eq!(s.check_well_formed(), Ok(()));
}

#[test]
fn req_20_direct_pay_enforces_grant_lifetime_cap() {
    let s = state_with_agent(1000, 1000, 100);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 70, 200, 100, 240).unwrap();
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            31,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::GrantLimitExceeded)
    );
    let s = direct_pay(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        30,
        TokenProgram::LegacySpl,
        250,
    )
    .unwrap();
    assert_eq!(s.check_well_formed(), Ok(()));
}

#[test]
fn req_21_direct_pay_enforces_unreserved_liquidity_and_updates_accounting() {
    let s = state_with_agent(1000, 100, 500);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 60, 200, 100, 240).unwrap();
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            41,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::InsufficientUnreservedLiquidity)
    );
    let s = direct_pay(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        40,
        TokenProgram::LegacySpl,
        250,
    )
    .unwrap();
    assert_eq!(s.vault_balance, 60);
    assert_eq!(s.policy.as_ref().unwrap().spent, 40);
    assert_eq!(s.policy.as_ref().unwrap().reserved, 60);
    assert_eq!(s.check_well_formed(), Ok(()));
}

#[test]
fn req_22_reserve_session_requires_grant_agent_signer() {
    let s = state_with_agent(1000, 500, 400);
    assert_eq!(
        reserve_session(&s, pk(ATTACKER), pk(AGENT_A), 1, 100, 200, 100, 240),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        reserve_session(&s, pk(AGENT_B), pk(AGENT_B), 1, 100, 200, 100, 240),
        Err(Error::GrantNotFound)
    );
}

#[test]
fn req_23_reserve_session_checks_grant_active_before_session_replay() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 5, 100, 200, 100, 240).unwrap();
    let s = revoke_agent(&s, pk(OWNER), pk(AGENT_A)).unwrap();
    // Replaying session_id 5 on a revoked grant must return GrantInactive, not SessionIdAlreadyUsed.
    assert_eq!(
        reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 5, 100, 200, 100, 240),
        Err(Error::GrantInactive)
    );
    assert_eq!(
        reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 6, 100, 200, 100, 240),
        Err(Error::GrantInactive)
    );
}

#[test]
fn req_24_reserve_session_requires_positive_max_and_future_expiry() {
    let s = state_with_agent(1000, 500, 400);
    assert_eq!(
        reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 0, 200, 100, 240),
        Err(Error::InvalidAmount)
    );
    assert_eq!(
        reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 100, 100, 100, 240),
        Err(Error::InvalidExpiry)
    );
    assert_eq!(
        reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 100, 99, 100, 240),
        Err(Error::InvalidExpiry)
    );
    let s2 = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 100, 101, 100, 240).unwrap();
    assert_eq!(s2.check_well_formed(), Ok(()));
}

#[test]
fn req_25_reserve_session_enforces_unique_session_id() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 100, 200, 100, 240).unwrap();
    assert_eq!(
        reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 50, 300, 100, 240),
        Err(Error::SessionIdAlreadyUsed)
    );
    // Even after closing session 1, session_id 1 cannot be reused.
    let s = close_session(&s, pk(OWNER), pk(AGENT_A), 1, 150).unwrap();
    assert_eq!(
        reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 50, 300, 150, 240),
        Err(Error::SessionIdAlreadyUsed)
    );
    // Even after settling session 2, session_id 2 cannot be reused.
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 2, 100, 300, 150, 240).unwrap();
    let s = settle_session(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        2,
        pk(MINT),
        pk(RECIP_A),
        50,
        200,
        TokenProgram::LegacySpl,
    )
    .unwrap();
    assert_eq!(
        reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 2, 50, 400, 200, 240),
        Err(Error::SessionIdAlreadyUsed)
    );
}

#[test]
fn req_26_reserve_session_enforces_org_grant_and_liquidity_caps() {
    let s_org = state_with_agent(100, 500, 200);
    assert_eq!(
        reserve_session(&s_org, pk(AGENT_A), pk(AGENT_A), 1, 101, 200, 100, 240),
        Err(Error::OrgLimitExceeded)
    );
    let s_grant = state_with_agent(1000, 500, 100);
    assert_eq!(
        reserve_session(&s_grant, pk(AGENT_A), pk(AGENT_A), 1, 101, 200, 100, 240),
        Err(Error::GrantLimitExceeded)
    );
    let s_liq = state_with_agent(1000, 80, 500);
    assert_eq!(
        reserve_session(&s_liq, pk(AGENT_A), pk(AGENT_A), 1, 81, 200, 100, 240),
        Err(Error::InsufficientUnreservedLiquidity)
    );
}

#[test]
fn req_27_reserve_session_opens_session_and_increments_reserved() {
    let s = state_with_agent(1000, 500, 400);
    let s2 = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 7, 150, 500, 100, 240).unwrap();
    assert_eq!(s2.vault_balance, 500);
    assert_eq!(s2.policy.as_ref().unwrap().reserved, 150);
    let sk = SessionKey {
        grant: GrantKey {
            policy: PolicyKey {
                owner: pk(OWNER),
                policy_id: POLICY_ID,
            },
            agent: pk(AGENT_A),
        },
        session_id: 7,
    };
    let sess = s2.find_session(&sk).unwrap();
    assert_eq!(sess.status, SessionStatus::Open);
    assert_eq!(sess.settled_amount, 0);
    assert_eq!(sess.maximum, 150);
    assert_eq!(s2.check_well_formed(), Ok(()));
}

#[test]
fn req_28_settle_session_requires_agent_pinned_recipient_mint_and_spl() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 150, 500, 100, 240).unwrap();
    assert_eq!(
        settle_session(
            &s,
            pk(ATTACKER),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            50,
            200,
            TokenProgram::LegacySpl
        ),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        settle_session(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_B),
            50,
            200,
            TokenProgram::LegacySpl
        ),
        Err(Error::InvalidRecipient)
    );
    assert_eq!(
        settle_session(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(OTHER_MINT),
            pk(RECIP_A),
            50,
            200,
            TokenProgram::LegacySpl
        ),
        Err(Error::InvalidMint)
    );
    assert_eq!(
        settle_session(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            50,
            200,
            TokenProgram::Token2022
        ),
        Err(Error::UnsupportedTokenProgram)
    );
}

#[test]
fn req_29_settle_session_rejects_settled_and_closed_sessions() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 100, 500, 100, 240).unwrap();
    let s_settled = settle_session(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        50,
        200,
        TokenProgram::LegacySpl,
    )
    .unwrap();
    assert_eq!(
        settle_session(
            &s_settled,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            10,
            201,
            TokenProgram::LegacySpl
        ),
        Err(Error::SessionNotOpen)
    );

    let s_closed = close_session(&s, pk(OWNER), pk(AGENT_A), 1, 200).unwrap();
    assert_eq!(
        settle_session(
            &s_closed,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            10,
            201,
            TokenProgram::LegacySpl
        ),
        Err(Error::SessionNotOpen)
    );
}

#[test]
fn req_30_settle_session_requires_strict_pre_expiry_now_lt_expires_at() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 100, 500, 100, 240).unwrap();
    // Exact boundary now == expires_at must fail.
    assert_eq!(
        settle_session(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            50,
            500,
            TokenProgram::LegacySpl
        ),
        Err(Error::SessionExpired)
    );
    // Past expiry must fail.
    assert_eq!(
        settle_session(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            50,
            501,
            TokenProgram::LegacySpl
        ),
        Err(Error::SessionExpired)
    );
    // Strictly before expiry (now == expires_at - 1) succeeds.
    let s2 = settle_session(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        50,
        499,
        TokenProgram::LegacySpl,
    )
    .unwrap();
    assert_eq!(s2.check_well_formed(), Ok(()));
}

#[test]
fn req_31_settle_session_enforces_positive_amount_le_maximum() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 100, 500, 100, 240).unwrap();
    assert_eq!(
        settle_session(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            0,
            200,
            TokenProgram::LegacySpl
        ),
        Err(Error::InvalidAmount)
    );
    assert_eq!(
        settle_session(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            101,
            200,
            TokenProgram::LegacySpl
        ),
        Err(Error::ExceedsSessionMaximum)
    );
}

#[test]
fn req_32_settle_session_transfers_and_releases_remainder() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 200, 500, 100, 240).unwrap();
    let s = settle_session(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        75,
        200,
        TokenProgram::LegacySpl,
    )
    .unwrap();
    assert_eq!(s.vault_balance, 425);
    assert_eq!(s.policy.as_ref().unwrap().spent, 75);
    assert_eq!(s.policy.as_ref().unwrap().reserved, 0);
    // Remaining 125 from reservation is now withdrawable as unreserved liquidity.
    let s = withdraw_unreserved(&s, pk(OWNER), pk(MINT), 425, TokenProgram::LegacySpl).unwrap();
    assert_eq!(s.vault_balance, 0);
    assert_eq!(s.check_well_formed(), Ok(()));
}

#[test]
fn req_33_settle_session_succeeds_after_grant_revocation() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 200, 500, 100, 240).unwrap();
    let s = revoke_agent(&s, pk(OWNER), pk(AGENT_A)).unwrap();
    let s = settle_session(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        120,
        499,
        TokenProgram::LegacySpl,
    )
    .unwrap();
    assert_eq!(s.policy.as_ref().unwrap().spent, 120);
    assert_eq!(s.policy.as_ref().unwrap().reserved, 0);
    assert_eq!(s.vault_balance, 380);
    assert_eq!(s.check_well_formed(), Ok(()));
}

#[test]
fn req_34_revoke_agent_requires_policy_owner_and_existing_grant() {
    let s = state_with_agent(1000, 500, 400);
    assert_eq!(
        revoke_agent(&s, pk(ATTACKER), pk(AGENT_A)),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        revoke_agent(&s, pk(AGENT_A), pk(AGENT_A)),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        revoke_agent(&s, pk(OWNER), pk(AGENT_B)),
        Err(Error::GrantNotFound)
    );
}

#[test]
fn req_35_revoke_agent_idempotent_and_preserves_open_sessions() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 150, 500, 100, 240).unwrap();
    let s1 = revoke_agent(&s, pk(OWNER), pk(AGENT_A)).unwrap();
    let s2 = revoke_agent(&s1, pk(OWNER), pk(AGENT_A)).unwrap();
    assert_eq!(s1, s2);
    assert_eq!(s2.policy.as_ref().unwrap().reserved, 150);
    assert_eq!(s2.sessions[0].status, SessionStatus::Open);
    assert_eq!(s2.check_well_formed(), Ok(()));
}

#[test]
fn req_36_close_session_rejects_terminal_sessions_before_auth() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 100, 500, 100, 240).unwrap();
    let s_closed = close_session(&s, pk(OWNER), pk(AGENT_A), 1, 150).unwrap();
    // Even an unauthorized caller before expiry gets SessionNotOpen on a terminal session.
    assert_eq!(
        close_session(&s_closed, pk(ATTACKER), pk(AGENT_A), 1, 151),
        Err(Error::SessionNotOpen)
    );
    assert_eq!(
        close_session(&s_closed, pk(OWNER), pk(AGENT_A), 1, 600),
        Err(Error::SessionNotOpen)
    );
}

#[test]
fn req_37_close_session_owner_anytime_or_permissionless_at_expiry() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 100, 500, 100, 240).unwrap();
    // Non-owner before expiry rejected (including agent itself).
    assert_eq!(
        close_session(&s, pk(ATTACKER), pk(AGENT_A), 1, 499),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        close_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 499),
        Err(Error::Unauthorized)
    );
    // Owner may close early.
    let s_early = close_session(&s, pk(OWNER), pk(AGENT_A), 1, 101).unwrap();
    assert_eq!(s_early.sessions[0].status, SessionStatus::Closed);
    // Permissionless caller succeeds at exact expiry now == expires_at.
    let s_exp = close_session(&s, pk(ATTACKER), pk(AGENT_A), 1, 500).unwrap();
    assert_eq!(s_exp.sessions[0].status, SessionStatus::Closed);
    assert_eq!(s_exp.check_well_formed(), Ok(()));
}

#[test]
fn req_38_close_session_releases_reservation_even_if_revoked() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 150, 500, 100, 240).unwrap();
    let s = revoke_agent(&s, pk(OWNER), pk(AGENT_A)).unwrap();
    let s = close_session(&s, pk(ATTACKER), pk(AGENT_A), 1, 500).unwrap();
    assert_eq!(s.policy.as_ref().unwrap().reserved, 0);
    assert_eq!(s.policy.as_ref().unwrap().spent, 0);
    assert_eq!(s.vault_balance, 500);
    assert_eq!(s.sessions[0].status, SessionStatus::Closed);
    assert_eq!(s.sessions[0].settled_amount, 0);
    assert_eq!(s.check_well_formed(), Ok(()));
}

#[test]
fn req_39_withdraw_unreserved_requires_owner_mint_and_legacy_spl() {
    let s = initialized_state(1000, 500);
    assert_eq!(
        withdraw_unreserved(&s, pk(ATTACKER), pk(MINT), 50, TokenProgram::LegacySpl),
        Err(Error::Unauthorized)
    );
    assert_eq!(
        withdraw_unreserved(&s, pk(OWNER), pk(OTHER_MINT), 50, TokenProgram::LegacySpl),
        Err(Error::InvalidMint)
    );
    assert_eq!(
        withdraw_unreserved(&s, pk(OWNER), pk(MINT), 50, TokenProgram::Token2022),
        Err(Error::UnsupportedTokenProgram)
    );
}

#[test]
fn req_40_withdraw_unreserved_bounded_by_unreserved_vault_balance() {
    let s = state_with_agent(1000, 500, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 300, 500, 100, 240).unwrap();
    assert_eq!(
        withdraw_unreserved(&s, pk(OWNER), pk(MINT), 0, TokenProgram::LegacySpl),
        Err(Error::InvalidAmount)
    );
    assert_eq!(
        withdraw_unreserved(&s, pk(OWNER), pk(MINT), 201, TokenProgram::LegacySpl),
        Err(Error::InsufficientUnreservedLiquidity)
    );
    let s2 = withdraw_unreserved(&s, pk(OWNER), pk(MINT), 200, TokenProgram::LegacySpl).unwrap();
    assert_eq!(s2.vault_balance, 300);
    assert_eq!(s2.check_well_formed(), Ok(()));
}

#[test]
fn req_41_withdraw_unreserved_preserves_solvency_and_accounting() {
    let s = state_with_agent(1000, 600, 400);
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 250, 500, 100, 240).unwrap();
    let s2 = withdraw_unreserved(&s, pk(OWNER), pk(MINT), 350, TokenProgram::LegacySpl).unwrap();
    assert_eq!(s2.policy, s.policy);
    assert_eq!(s2.grants, s.grants);
    assert_eq!(s2.sessions, s.sessions);
    assert_eq!(s2.vault_balance, 250);
    assert!(s2.policy.as_ref().unwrap().reserved <= s2.vault_balance);
    assert_eq!(s2.check_well_formed(), Ok(()));
}

#[test]
fn req_43_checked_u64_arithmetic_u64_max_boundaries() {
    assert_eq!(checked_add(u64::MAX, 1), Err(Error::ArithmeticOverflow));
    assert_eq!(checked_sub(0, 1), Err(Error::ArithmeticOverflow));

    // At u64::MAX lifetime limit, exceeding remaining returns OrgLimitExceeded, not ArithmeticOverflow.
    let s = state_with_agent(u64::MAX, u64::MAX, u64::MAX);
    let s = direct_pay(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        1,
        pk(MINT),
        pk(RECIP_A),
        u64::MAX - 5,
        TokenProgram::LegacySpl,
        250,
    )
    .unwrap();
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            2,
            pk(MINT),
            pk(RECIP_A),
            10,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::OrgLimitExceeded)
    );
    let s = direct_pay(
        &s,
        pk(AGENT_A),
        pk(AGENT_A),
        2,
        pk(MINT),
        pk(RECIP_A),
        5,
        TokenProgram::LegacySpl,
        250,
    )
    .unwrap();
    assert_eq!(s.policy.as_ref().unwrap().spent, u64::MAX);
    assert_eq!(s.vault_balance, 0);
    assert_eq!(s.check_well_formed(), Ok(()));
}

#[test]
fn rt_07_stray_deposit_resilience_and_cap_isolation() {
    let s = state_with_agent(100, 100, 100);
    // External attacker or accidental sender transfers 10_000 tokens straight into vault.
    let s = step(&s, &Instruction::StrayDeposit { amount: 10_000 }).unwrap();
    assert_eq!(s.vault_balance, 10_100);
    assert_eq!(s.policy.as_ref().unwrap().lifetime_limit, 100);
    assert_eq!(s.check_well_formed(), Ok(()));

    // Agent still cannot exceed org lifetime_limit of 100 despite 10_100 in vault.
    assert_eq!(
        direct_pay(
            &s,
            pk(AGENT_A),
            pk(AGENT_A),
            1,
            pk(MINT),
            pk(RECIP_A),
            101,
            TokenProgram::LegacySpl,
            250
        ),
        Err(Error::OrgLimitExceeded)
    );

    // Owner can withdraw the stray surplus while preserving full solvency for active reservations.
    let s = reserve_session(&s, pk(AGENT_A), pk(AGENT_A), 1, 60, 500, 100, 240).unwrap();
    let s = withdraw_unreserved(&s, pk(OWNER), pk(MINT), 10_040, TokenProgram::LegacySpl).unwrap();
    assert_eq!(s.vault_balance, 60);
    assert_eq!(s.policy.as_ref().unwrap().reserved, 60);
    assert_eq!(s.check_well_formed(), Ok(()));

    // Zero-amount stray transfer is a valid no-op; u64 overflow rejects cleanly.
    let s0 = stray_deposit(&s, 0).unwrap();
    assert_eq!(s0, s);
    assert_eq!(stray_deposit(&s, u64::MAX), Err(Error::ArithmeticOverflow));
}
