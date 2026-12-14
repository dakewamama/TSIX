#![forbid(unsafe_code)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use spending_engine::{
    step, Error, GrantKey, Instruction, PolicyKey, Pubkey, SessionKey, SessionStatus, TokenProgram,
    WorldState,
};

fn pk_from_id(id: u64) -> Pubkey {
    let mut out = [0u8; 32];
    out[..8].copy_from_slice(&id.to_le_bytes());
    out
}

fn id_from_pk(pk: Pubkey) -> u64 {
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&pk[..8]);
    u64::from_le_bytes(buf)
}

fn rs10_setup_instructions() -> Vec<Instruction> {
    let owner = pk_from_id(1);
    let mint = pk_from_id(100);
    let vault = pk_from_id(200);
    let agent = pk_from_id(10);
    let recip = pk_from_id(301);
    vec![
        Instruction::InitializePolicy {
            owner,
            policy_id: 10,
            mint,
            vault,
            lifetime_limit: 100,
            token_program: TokenProgram::LegacySpl,
            bump: 254,
        },
        Instruction::Deposit {
            caller: owner,
            mint,
            amount: 100,
            token_program: TokenProgram::LegacySpl,
        },
        Instruction::GrantAgent {
            caller: owner,
            agent,
            recipient_token_account: recip,
            recipient_mint: mint,
            token_program: TokenProgram::LegacySpl,
            grant_limit: 100,
            bump: 253,
        },
    ]
}

fn ix_direct_60() -> Instruction {
    Instruction::DirectPay {
        caller: pk_from_id(10),
        agent: pk_from_id(10),
        payment_id: 1,
        mint: pk_from_id(100),
        recipient_token_account: pk_from_id(301),
        amount: 60,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 251,
    }
}

fn ix_reserve_50() -> Instruction {
    Instruction::ReserveSession {
        caller: pk_from_id(10),
        agent: pk_from_id(10),
        session_id: 1,
        maximum: 50,
        expires_at: 200,
        now: 100,
        session_bump: 250,
    }
}

fn ix_settle_30() -> Instruction {
    Instruction::SettleSession {
        caller: pk_from_id(10),
        agent: pk_from_id(10),
        session_id: 1,
        mint: pk_from_id(100),
        recipient_token_account: pk_from_id(301),
        amount: 30,
        now: 150,
        token_program: TokenProgram::LegacySpl,
    }
}

fn run_base_setup() -> WorldState {
    let mut s = WorldState::empty();
    for ix in rs10_setup_instructions() {
        s = step(&s, &ix).expect("RS-10 setup step must succeed");
        assert_eq!(s.check_well_formed(), Ok(()));
    }
    s
}

#[test]
fn rs10_scenario1_direct_60_then_reserve_50_refused() {
    let s0 = run_base_setup();
    let s1 = step(&s0, &ix_direct_60()).expect("60 directPay under 100 budget succeeds");
    assert_eq!(s1.check_well_formed(), Ok(()));
    assert_eq!(s1.vault_balance, 40);
    let p1 = s1.policy.as_ref().expect("policy initialized");
    assert_eq!(p1.spent, 60);
    assert_eq!(p1.reserved, 0);

    let err = step(&s1, &ix_reserve_50()).expect_err("50 reserveSession after 60 spent must fail");
    assert_eq!(err, Error::OrgLimitExceeded);
    assert_eq!(s1.check_well_formed(), Ok(()));
}

#[test]
fn rs10_scenario2_reserve_50_then_direct_60_refused() {
    let s0 = run_base_setup();
    let s1 = step(&s0, &ix_reserve_50()).expect("50 reserveSession under 100 budget succeeds");
    assert_eq!(s1.check_well_formed(), Ok(()));
    assert_eq!(s1.vault_balance, 100);
    let p1 = s1.policy.as_ref().expect("policy initialized");
    assert_eq!(p1.spent, 0);
    assert_eq!(p1.reserved, 50);

    let err = step(&s1, &ix_direct_60()).expect_err("60 directPay with 50 reserved must fail");
    assert_eq!(err, Error::OrgLimitExceeded);
    assert_eq!(s1.check_well_formed(), Ok(()));
}

#[test]
fn rs10_scenario3_partial_settle_30_releases_20_then_direct_60_succeeds() {
    let s0 = run_base_setup();
    let s1 = step(&s0, &ix_reserve_50()).expect("50 reserveSession succeeds");
    let s2 = step(&s1, &ix_settle_30()).expect("30 partial settle releases 20");
    assert_eq!(s2.check_well_formed(), Ok(()));
    assert_eq!(s2.vault_balance, 70);
    let p2 = s2.policy.as_ref().expect("policy initialized");
    assert_eq!(p2.spent, 30);
    assert_eq!(p2.reserved, 0);

    let s3 = step(&s2, &ix_direct_60()).expect("60 directPay succeeds after 20 released");
    assert_eq!(s3.check_well_formed(), Ok(()));
    assert_eq!(s3.vault_balance, 10);
    let p3 = s3.policy.as_ref().expect("policy initialized");
    assert_eq!(p3.spent, 90);
    assert_eq!(p3.reserved, 0);

    // Exact boundary check: 11 exceeds remaining 10, while 10 exhausts the budget cleanly.
    let over = Instruction::DirectPay {
        caller: pk_from_id(10),
        agent: pk_from_id(10),
        payment_id: 2,
        mint: pk_from_id(100),
        recipient_token_account: pk_from_id(301),
        amount: 11,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 249,
    };
    assert_eq!(step(&s3, &over), Err(Error::OrgLimitExceeded));

    let exact = Instruction::DirectPay {
        caller: pk_from_id(10),
        agent: pk_from_id(10),
        payment_id: 2,
        mint: pk_from_id(100),
        recipient_token_account: pk_from_id(301),
        amount: 10,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 249,
    };
    let s4 = step(&s3, &exact).expect("final 10 exhausts remaining budget");
    assert_eq!(s4.check_well_formed(), Ok(()));
    assert_eq!(s4.vault_balance, 0);
    assert_eq!(s4.policy.as_ref().expect("policy").spent, 100);
}

fn multi_agent_contention_trace() -> Vec<(Instruction, bool)> {
    let owner = pk_from_id(1);
    let mint = pk_from_id(100);
    let vault = pk_from_id(200);
    let agent1 = pk_from_id(10);
    let agent2 = pk_from_id(20);
    let recip1 = pk_from_id(301);
    let recip2 = pk_from_id(302);
    let bystander = pk_from_id(99);

    vec![
        (
            Instruction::InitializePolicy {
                owner,
                policy_id: 11,
                mint,
                vault,
                lifetime_limit: 100,
                token_program: TokenProgram::LegacySpl,
                bump: 254,
            },
            true,
        ),
        (
            Instruction::Deposit {
                caller: owner,
                mint,
                amount: 100,
                token_program: TokenProgram::LegacySpl,
            },
            true,
        ),
        // Oversubscribed grants: 80 + 80 = 160 > 100 shared org cap.
        (
            Instruction::GrantAgent {
                caller: owner,
                agent: agent1,
                recipient_token_account: recip1,
                recipient_mint: mint,
                token_program: TokenProgram::LegacySpl,
                grant_limit: 80,
                bump: 253,
            },
            true,
        ),
        (
            Instruction::GrantAgent {
                caller: owner,
                agent: agent2,
                recipient_token_account: recip2,
                recipient_mint: mint,
                token_program: TokenProgram::LegacySpl,
                grant_limit: 80,
                bump: 252,
            },
            true,
        ),
        // Agent 1 reserves 50 against shared 100 org budget.
        (
            Instruction::ReserveSession {
                caller: agent1,
                agent: agent1,
                session_id: 1,
                maximum: 50,
                expires_at: 200,
                now: 100,
                session_bump: 250,
            },
            true,
        ),
        // Agent 2 tries 60 directPay -> refused by shared org cap despite 80 grant cap.
        (
            Instruction::DirectPay {
                caller: agent2,
                agent: agent2,
                payment_id: 1,
                mint,
                recipient_token_account: recip2,
                amount: 60,
                token_program: TokenProgram::LegacySpl,
                receipt_bump: 249,
            },
            false,
        ),
        // Agent 2 reserves 40 -> total reserved = 90.
        (
            Instruction::ReserveSession {
                caller: agent2,
                agent: agent2,
                session_id: 2,
                maximum: 40,
                expires_at: 250,
                now: 100,
                session_bump: 248,
            },
            true,
        ),
        // Agent 1 tries 20 directPay -> refused (90 + 20 > 100).
        (
            Instruction::DirectPay {
                caller: agent1,
                agent: agent1,
                payment_id: 2,
                mint,
                recipient_token_account: recip1,
                amount: 20,
                token_program: TokenProgram::LegacySpl,
                receipt_bump: 247,
            },
            false,
        ),
        // Owner revokes Agent 1 while session 1 is still Open.
        (
            Instruction::RevokeAgent {
                caller: owner,
                agent: agent1,
            },
            true,
        ),
        // Agent 1 settles session 1 at 30 after revocation, releasing 20 back to org cap.
        (
            Instruction::SettleSession {
                caller: agent1,
                agent: agent1,
                session_id: 1,
                mint,
                recipient_token_account: recip1,
                amount: 30,
                now: 199,
                token_program: TokenProgram::LegacySpl,
            },
            true,
        ),
        // Bystander closes Agent 2's session at exact expiry, releasing 40 back to org cap.
        (
            Instruction::CloseSession {
                caller: bystander,
                agent: agent2,
                session_id: 2,
                now: 250,
            },
            true,
        ),
        // Agent 2 can now execute 60 directPay cleanly (30 + 60 = 90 <= 100).
        (
            Instruction::DirectPay {
                caller: agent2,
                agent: agent2,
                payment_id: 1,
                mint,
                recipient_token_account: recip2,
                amount: 60,
                token_program: TokenProgram::LegacySpl,
                receipt_bump: 246,
            },
            true,
        ),
    ]
}

#[test]
fn rs10_multi_agent_shared_budget_contention_and_release() {
    let mut state = WorldState::empty();
    for (idx, (ix, should_succeed)) in multi_agent_contention_trace().into_iter().enumerate() {
        match step(&state, &ix) {
            Ok(next) => {
                assert!(should_succeed, "step {idx} unexpectedly succeeded: {ix:?}");
                assert_eq!(next.check_well_formed(), Ok(()));
                state = next;
            }
            Err(err) => {
                assert!(
                    !should_succeed,
                    "step {idx} unexpectedly failed with {err}: {ix:?}"
                );
                assert_eq!(err, Error::OrgLimitExceeded);
            }
        }
    }

    let policy = state.policy.as_ref().expect("policy initialized");
    assert_eq!(policy.spent, 90);
    assert_eq!(policy.reserved, 0);
    assert_eq!(state.vault_balance, 10);

    let pk = PolicyKey {
        owner: pk_from_id(1),
        policy_id: 11,
    };
    let g1 = state
        .find_grant(&GrantKey {
            policy: pk,
            agent: pk_from_id(10),
        })
        .expect("agent1 grant exists");
    assert!(!g1.active);
    assert_eq!(g1.spent, 30);
    assert_eq!(g1.reserved, 0);

    let g2 = state
        .find_grant(&GrantKey {
            policy: pk,
            agent: pk_from_id(20),
        })
        .expect("agent2 grant exists");
    assert!(g2.active);
    assert_eq!(g2.spent, 60);
    assert_eq!(g2.reserved, 0);

    let s1 = state
        .find_session(&SessionKey {
            grant: g1.key(),
            session_id: 1,
        })
        .expect("session 1 exists");
    assert_eq!(s1.status, SessionStatus::Settled);
    assert_eq!(s1.settled_amount, 30);

    let s2 = state
        .find_session(&SessionKey {
            grant: g2.key(),
            session_id: 2,
        })
        .expect("session 2 exists");
    assert_eq!(s2.status, SessionStatus::Closed);
    assert_eq!(s2.settled_amount, 0);
}

#[test]
fn rs10_swig_monotonic_limit_counterexample_matches_lean() {
    #[derive(Debug, PartialEq, Eq)]
    enum SwigErr {
        PermissionDeniedInsufficientBalance,
        InsufficientAtaBalance,
    }

    struct SwigChannel {
        ata_balance: u64,
        token_limit_remaining: u64,
        channel_deposit: u64,
        channel_settled: u64,
        sealed: bool,
    }

    let mut swig = SwigChannel {
        ata_balance: 100,
        token_limit_remaining: 100,
        channel_deposit: 0,
        channel_settled: 0,
        sealed: false,
    };

    // Open 50-unit channel through Swig: debits both ATA balance and monotonic TokenLimit.
    assert!(50 <= swig.token_limit_remaining && 50 <= swig.ata_balance);
    swig.ata_balance -= 50;
    swig.token_limit_remaining -= 50;
    swig.channel_deposit = 50;

    // Settle and seal at 30, then withdrawPayer refunds 20 to the Swig ATA without crediting TokenLimit.
    swig.channel_settled = 30;
    swig.sealed = true;
    let refund = swig.channel_deposit - swig.channel_settled;
    assert_eq!(refund, 20);
    swig.ata_balance += refund;

    assert_eq!(swig.ata_balance, 70);
    assert_eq!(swig.token_limit_remaining, 50);

    // Direct 60-unit transfer fails with Swig custom error 3011 (PermissionDeniedInsufficientBalance
    // in docs/research/rs-01-swig.md) despite 70 remaining in the ATA.
    let transfer_60 = if 60 > swig.token_limit_remaining {
        Err(SwigErr::PermissionDeniedInsufficientBalance)
    } else if 60 > swig.ata_balance {
        Err(SwigErr::InsufficientAtaBalance)
    } else {
        Ok(())
    };
    assert_eq!(
        transfer_60,
        Err(SwigErr::PermissionDeniedInsufficientBalance)
    );
}

#[test]
fn rs10_swig_recurring_limit_window_and_refill_matches_lean() {
    #[derive(Debug, PartialEq, Eq)]
    enum SwigErr {
        InsufficientFunds,
        InsufficientAtaBalance,
    }

    struct SwigRecurringChannel {
        ata_balance: u64,
        limit: u64,
        current_amount: u64,
        window: u64,
        last_reset: u64,
        channel_deposit: u64,
        channel_settled: u64,
    }

    impl SwigRecurringChannel {
        fn effective(&self, slot: u64) -> (u64, u64) {
            if self.window > 0 && slot.saturating_sub(self.last_reset) > self.window {
                (self.limit, (slot / self.window) * self.window)
            } else {
                (self.current_amount, self.last_reset)
            }
        }

        fn direct_transfer(&mut self, amount: u64, slot: u64) -> Result<(), SwigErr> {
            let (effective, next_reset) = self.effective(slot);
            if amount > effective {
                return Err(SwigErr::InsufficientFunds);
            }
            if amount > self.ata_balance {
                return Err(SwigErr::InsufficientAtaBalance);
            }
            self.ata_balance -= amount;
            self.current_amount = effective - amount;
            self.last_reset = next_reset;
            Ok(())
        }
    }

    let mut swig = SwigRecurringChannel {
        ata_balance: 100,
        limit: 100,
        current_amount: 100,
        window: 100,
        last_reset: 0,
        channel_deposit: 0,
        channel_settled: 0,
    };

    // Open 50-unit channel at slot 10 within window [0, 100].
    let (eff, next_reset) = swig.effective(10);
    assert_eq!((eff, next_reset), (100, 0));
    swig.ata_balance -= 50;
    swig.current_amount = eff - 50;
    swig.last_reset = next_reset;
    swig.channel_deposit = 50;

    // Seal at 30 and withdrawPayer refunds 20 to ATA without crediting current_amount.
    swig.channel_settled = 30;
    swig.ata_balance += swig.channel_deposit - swig.channel_settled;
    assert_eq!(swig.ata_balance, 70);
    assert_eq!(swig.current_amount, 50);

    // At slot 100 (100 - 0 <= 100, exact window boundary), refill is not due yet.
    assert_eq!(
        swig.direct_transfer(60, 100),
        Err(SwigErr::InsufficientFunds)
    );
    assert_eq!(swig.ata_balance, 70);
    assert_eq!(swig.current_amount, 50);

    // At slot 101 (101 - 0 > 100), current_amount refills to limit=100 and the 60-unit spend fits.
    assert_eq!(swig.direct_transfer(60, 101), Ok(()));
    assert_eq!(swig.ata_balance, 10);
    assert_eq!(swig.current_amount, 40);
    assert_eq!(swig.last_reset, 100);
}

fn format_tp(tp: TokenProgram) -> String {
    match tp {
        TokenProgram::LegacySpl => "LEGACY".to_string(),
        TokenProgram::Token2022 => "TOKEN2022".to_string(),
        TokenProgram::Other(k) => format!("OTHER:{}", id_from_pk(k)),
    }
}

fn format_summary(s: &WorldState) -> String {
    let (has_policy, p_limit, p_spent, p_res) = match &s.policy {
        None => (0u8, 0u64, 0u64, 0u64),
        Some(p) => (1u8, p.lifetime_limit, p.spent, p.reserved),
    };
    let grants_count = s.grants.len();
    let active_grants = s.grants.iter().filter(|g| g.active).count();
    let g_spent: u128 = s.sum_grant_spent();
    let g_res: u128 = s.sum_grant_reserved();
    let sessions_count = s.sessions.len();
    let open_sess = s
        .sessions
        .iter()
        .filter(|sess| sess.status == SessionStatus::Open)
        .count();
    let settled_sess = s
        .sessions
        .iter()
        .filter(|sess| sess.status == SessionStatus::Settled)
        .count();
    let closed_sess = s
        .sessions
        .iter()
        .filter(|sess| sess.status == SessionStatus::Closed)
        .count();
    let settled_sum: u128 = s
        .sessions
        .iter()
        .map(|sess| u128::from(sess.settled_amount))
        .sum();
    let open_max_sum: u128 = s
        .sessions
        .iter()
        .filter(|sess| sess.status == SessionStatus::Open)
        .map(|sess| u128::from(sess.maximum))
        .sum();
    let receipts_count = s.receipts.len();
    let receipt_sum: u128 = s.receipts.iter().map(|r| u128::from(r.amount)).sum();

    format!(
        "OK hasPolicy={has_policy} vault={} pLimit={p_limit} pSpent={p_spent} pRes={p_res} \
         grants={grants_count} activeGrants={active_grants} gSpent={g_spent} gRes={g_res} \
         sessions={sessions_count} openSess={open_sess} settledSess={settled_sess} \
         closedSess={closed_sess} settledSum={settled_sum} openMaxSum={open_max_sum} \
         receipts={receipts_count} receiptSum={receipt_sum}",
        s.vault_balance
    )
}

fn encode_instruction(ix: &Instruction) -> String {
    match *ix {
        Instruction::InitializePolicy {
            owner,
            policy_id,
            mint,
            vault,
            lifetime_limit,
            token_program,
            bump,
        } => format!(
            "INIT {} {} {} {} {} {} {}",
            id_from_pk(owner),
            policy_id,
            id_from_pk(mint),
            id_from_pk(vault),
            lifetime_limit,
            format_tp(token_program),
            bump
        ),
        Instruction::Deposit {
            caller,
            mint,
            amount,
            token_program,
        } => format!(
            "DEPOSIT {} {} {} {}",
            id_from_pk(caller),
            id_from_pk(mint),
            amount,
            format_tp(token_program)
        ),
        Instruction::GrantAgent {
            caller,
            agent,
            recipient_token_account,
            recipient_mint,
            token_program,
            grant_limit,
            bump,
        } => format!(
            "GRANT {} {} {} {} {} {} {}",
            id_from_pk(caller),
            id_from_pk(agent),
            id_from_pk(recipient_token_account),
            id_from_pk(recipient_mint),
            format_tp(token_program),
            grant_limit,
            bump
        ),
        Instruction::DirectPay {
            caller,
            agent,
            payment_id,
            mint,
            recipient_token_account,
            amount,
            token_program,
            receipt_bump,
        } => format!(
            "DIRECT_PAY {} {} {} {} {} {} {} {}",
            id_from_pk(caller),
            id_from_pk(agent),
            payment_id,
            id_from_pk(recipient_token_account),
            id_from_pk(mint),
            amount,
            format_tp(token_program),
            receipt_bump
        ),
        Instruction::ReserveSession {
            caller,
            agent,
            session_id,
            maximum,
            expires_at,
            now,
            session_bump,
        } => format!(
            "RESERVE {} {} {} {} {} {} {}",
            id_from_pk(caller),
            id_from_pk(agent),
            session_id,
            maximum,
            expires_at,
            now,
            session_bump
        ),
        Instruction::SettleSession {
            caller,
            agent,
            session_id,
            mint,
            recipient_token_account,
            amount,
            now,
            token_program,
        } => format!(
            "SETTLE {} {} {} {} {} {} {} {}",
            id_from_pk(caller),
            id_from_pk(agent),
            session_id,
            id_from_pk(recipient_token_account),
            id_from_pk(mint),
            amount,
            now,
            format_tp(token_program)
        ),
        Instruction::RevokeAgent { caller, agent } => {
            format!("REVOKE {} {}", id_from_pk(caller), id_from_pk(agent))
        }
        Instruction::CloseSession {
            caller,
            agent,
            session_id,
            now,
        } => format!(
            "CLOSE {} {} {} {}",
            id_from_pk(caller),
            id_from_pk(agent),
            session_id,
            now
        ),
        Instruction::WithdrawUnreserved {
            caller,
            mint,
            amount,
            token_program,
        } => format!(
            "WITHDRAW {} {} {} {}",
            id_from_pk(caller),
            id_from_pk(mint),
            amount,
            format_tp(token_program)
        ),
        Instruction::StrayDeposit { amount } => format!("STRAY {amount}"),
    }
}

struct LeanOracle {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl LeanOracle {
    fn spawn(bin_path: &str) -> Self {
        let mut child = Command::new(bin_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap_or_else(|e| panic!("failed to spawn Lean oracle at '{bin_path}': {e}"));
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn send(&mut self, line: &str) -> String {
        writeln!(self.stdin, "{line}").expect("write to Lean oracle stdin");
        self.stdin.flush().expect("flush Lean oracle stdin");
        let mut resp = String::new();
        let n = self
            .stdout
            .read_line(&mut resp)
            .expect("read from Lean oracle stdout");
        assert!(
            n > 0,
            "Lean oracle closed stdout unexpectedly after '{line}'"
        );
        resp.trim_end_matches(['\r', '\n']).to_string()
    }

    fn shutdown(mut self) {
        drop(self.stdin);
        let status = self.child.wait().expect("wait for Lean oracle");
        assert!(status.success(), "Lean oracle exited with error: {status}");
    }
}

#[test]
fn rs10_differential_against_lean_oracle() {
    let bin_path = match std::env::var("SPENDING_AUTHORITY_LEAN_BIN") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => {
            println!("rs10_differential_lean SKIP: SPENDING_AUTHORITY_LEAN_BIN is not set");
            return;
        }
    };

    let mut oracle = LeanOracle::spawn(&bin_path);
    let mut total_steps = 0usize;
    let mut total_ok = 0usize;
    let mut total_err = 0usize;

    let mut scenario1 = rs10_setup_instructions();
    scenario1.push(ix_direct_60());
    scenario1.push(ix_reserve_50());

    let mut scenario2 = rs10_setup_instructions();
    scenario2.push(ix_reserve_50());
    scenario2.push(ix_direct_60());

    let mut scenario3 = rs10_setup_instructions();
    scenario3.push(ix_reserve_50());
    scenario3.push(ix_settle_30());
    scenario3.push(ix_direct_60());

    let multi_agent: Vec<Instruction> = multi_agent_contention_trace()
        .into_iter()
        .map(|(ix, _)| ix)
        .collect();

    let traces: [(&str, Vec<Instruction>); 4] = [
        ("scenario1", scenario1),
        ("scenario2", scenario2),
        ("scenario3", scenario3),
        ("multi_agent", multi_agent),
    ];

    for (name, trace) in traces {
        let mut state = WorldState::empty();
        let lean_reset = oracle.send("RESET");
        assert_eq!(
            format_summary(&state),
            lean_reset,
            "RESET mismatch on {name}"
        );

        for (step_idx, ix) in trace.iter().enumerate() {
            total_steps += 1;
            let cmd = encode_instruction(ix);
            let lean_out = oracle.send(&cmd);
            let rust_out = match step(&state, ix) {
                Ok(next) => {
                    assert_eq!(next.check_well_formed(), Ok(()));
                    state = next;
                    total_ok += 1;
                    format_summary(&state)
                }
                Err(err) => {
                    total_err += 1;
                    format!("ERR {err}")
                }
            };
            assert_eq!(
                rust_out, lean_out,
                "RS-10 differential mismatch in {name} step {step_idx} ({cmd}): Lean='{lean_out}' Rust='{rust_out}'"
            );
        }
    }

    println!(
        "rs10_differential_lean PASS: steps={total_steps}, ok={total_ok}, err={total_err}, resets=4"
    );
    oracle.shutdown();
}
