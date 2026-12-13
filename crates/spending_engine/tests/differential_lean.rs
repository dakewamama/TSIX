use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use spending_engine::{step, Instruction, Pubkey, SessionStatus, TokenProgram, WorldState};

struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self {
            state: seed ^ 0x9E37_79B9_7F4A_7C15,
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn range(&mut self, max_exclusive: u64) -> u64 {
        if max_exclusive == 0 {
            0
        } else {
            self.next_u64() % max_exclusive
        }
    }
}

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
        assert!(
            status.success(),
            "Lean oracle exited with non-zero status: {status}"
        );
    }
}

struct DiffRunner {
    oracle: LeanOracle,
    state: WorldState,
    step_count: usize,
    ok_count: usize,
    err_count: usize,
    resets: usize,
    kind_ok: [usize; 10],
    distinct_errs: BTreeSet<String>,
}

impl DiffRunner {
    fn new(bin_path: &str) -> Self {
        Self {
            oracle: LeanOracle::spawn(bin_path),
            state: WorldState::empty(),
            step_count: 0,
            ok_count: 0,
            err_count: 0,
            resets: 0,
            kind_ok: [0; 10],
            distinct_errs: BTreeSet::new(),
        }
    }

    fn reset(&mut self) {
        self.resets += 1;
        self.state = WorldState::empty();
        let lean_out = self.oracle.send("RESET");
        let rust_out = format_summary(&self.state);
        assert_eq!(
            rust_out, lean_out,
            "RESET mismatch at reset #{}: expected Lean '{}', actual Rust '{}'",
            self.resets, lean_out, rust_out
        );
    }

    fn apply(&mut self, ix: Instruction) -> bool {
        self.step_count += 1;
        let cmd = encode_instruction(&ix);
        let lean_out = self.oracle.send(&cmd);
        let (rust_out, succeeded) = match step(&self.state, &ix) {
            Ok(next) => {
                assert_eq!(
                    next.check_well_formed(),
                    Ok(()),
                    "Rust WellFormed violated at step {} ({cmd})",
                    self.step_count
                );
                self.state = next;
                self.ok_count += 1;
                (format_summary(&self.state), true)
            }
            Err(err) => {
                self.err_count += 1;
                self.distinct_errs.insert(err.to_string());
                (format!("ERR {err}"), false)
            }
        };
        assert_eq!(
            rust_out, lean_out,
            "Differential mismatch at step #{}!\n  instruction: {:?}\n  wire cmd:    {}\n  Lean output: {}\n  Rust output: {}",
            self.step_count, ix, cmd, lean_out, rust_out
        );
        if succeeded {
            let kind = match ix {
                Instruction::InitializePolicy { .. } => 0,
                Instruction::Deposit { .. } => 1,
                Instruction::GrantAgent { .. } => 2,
                Instruction::DirectPay { .. } => 3,
                Instruction::ReserveSession { .. } => 4,
                Instruction::SettleSession { .. } => 5,
                Instruction::RevokeAgent { .. } => 6,
                Instruction::CloseSession { .. } => 7,
                Instruction::WithdrawUnreserved { .. } => 8,
                Instruction::StrayDeposit { .. } => 9,
            };
            self.kind_ok[kind] += 1;
        }
        succeeded
    }

    fn finish(self) {
        self.oracle.shutdown();
    }
}

fn run_targeted_edge_suite(runner: &mut DiffRunner) {
    let owner = pk_from_id(1);
    let mint = pk_from_id(100);
    let wrong_mint = pk_from_id(101);
    let vault = pk_from_id(200);
    let agent1 = pk_from_id(10);
    let agent2 = pk_from_id(20);
    let recip1 = pk_from_id(301);
    let recip2 = pk_from_id(302);
    let attacker = pk_from_id(99);

    runner.reset();

    // Uninitialized errors across transitions.
    assert!(!runner.apply(Instruction::Deposit {
        caller: owner,
        mint,
        amount: 10,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(!runner.apply(Instruction::StrayDeposit { amount: 10 }));
    assert!(!runner.apply(Instruction::RevokeAgent {
        caller: owner,
        agent: agent1,
    }));

    // Init failures: Token-2022, Other token program, zero limit.
    assert!(!runner.apply(Instruction::InitializePolicy {
        owner,
        policy_id: 1,
        mint,
        vault,
        lifetime_limit: 1000,
        token_program: TokenProgram::Token2022,
        bump: 254,
    }));
    assert!(!runner.apply(Instruction::InitializePolicy {
        owner,
        policy_id: 1,
        mint,
        vault,
        lifetime_limit: 1000,
        token_program: TokenProgram::Other(pk_from_id(77)),
        bump: 254,
    }));
    assert!(!runner.apply(Instruction::InitializePolicy {
        owner,
        policy_id: 1,
        mint,
        vault,
        lifetime_limit: 0,
        token_program: TokenProgram::LegacySpl,
        bump: 254,
    }));

    // Valid init + duplicate init rejection.
    assert!(runner.apply(Instruction::InitializePolicy {
        owner,
        policy_id: 1,
        mint,
        vault,
        lifetime_limit: 1000,
        token_program: TokenProgram::LegacySpl,
        bump: 254,
    }));
    assert!(!runner.apply(Instruction::InitializePolicy {
        owner,
        policy_id: 2,
        mint,
        vault,
        lifetime_limit: 500,
        token_program: TokenProgram::LegacySpl,
        bump: 253,
    }));

    // Deposit edge cases: unauthorized, Token2022, wrong mint, zero amount, ok, overflow.
    assert!(!runner.apply(Instruction::Deposit {
        caller: attacker,
        mint,
        amount: 100,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(!runner.apply(Instruction::Deposit {
        caller: owner,
        mint,
        amount: 100,
        token_program: TokenProgram::Token2022,
    }));
    assert!(!runner.apply(Instruction::Deposit {
        caller: owner,
        mint: wrong_mint,
        amount: 100,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(!runner.apply(Instruction::Deposit {
        caller: owner,
        mint,
        amount: 0,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(runner.apply(Instruction::Deposit {
        caller: owner,
        mint,
        amount: 600,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(!runner.apply(Instruction::Deposit {
        caller: owner,
        mint,
        amount: u64::MAX,
        token_program: TokenProgram::LegacySpl,
    }));

    // Grant edge cases: self-vault recipient, wrong mint, Token2022, zero limit, valid, duplicate.
    assert!(!runner.apply(Instruction::GrantAgent {
        caller: owner,
        agent: agent1,
        recipient_token_account: vault,
        recipient_mint: mint,
        token_program: TokenProgram::LegacySpl,
        grant_limit: 500,
        bump: 252,
    }));
    assert!(!runner.apply(Instruction::GrantAgent {
        caller: owner,
        agent: agent1,
        recipient_token_account: recip1,
        recipient_mint: wrong_mint,
        token_program: TokenProgram::LegacySpl,
        grant_limit: 500,
        bump: 252,
    }));
    assert!(!runner.apply(Instruction::GrantAgent {
        caller: owner,
        agent: agent1,
        recipient_token_account: recip1,
        recipient_mint: mint,
        token_program: TokenProgram::Token2022,
        grant_limit: 500,
        bump: 252,
    }));
    assert!(!runner.apply(Instruction::GrantAgent {
        caller: owner,
        agent: agent1,
        recipient_token_account: recip1,
        recipient_mint: mint,
        token_program: TokenProgram::LegacySpl,
        grant_limit: 0,
        bump: 252,
    }));
    assert!(runner.apply(Instruction::GrantAgent {
        caller: owner,
        agent: agent1,
        recipient_token_account: recip1,
        recipient_mint: mint,
        token_program: TokenProgram::LegacySpl,
        grant_limit: 500,
        bump: 252,
    }));
    assert!(!runner.apply(Instruction::GrantAgent {
        caller: owner,
        agent: agent1,
        recipient_token_account: recip1,
        recipient_mint: mint,
        token_program: TokenProgram::LegacySpl,
        grant_limit: 500,
        bump: 252,
    }));

    // Direct pay: wrong recipient, replay, liquidity, grant cap.
    assert!(!runner.apply(Instruction::DirectPay {
        caller: agent1,
        agent: agent1,
        payment_id: 1,
        mint,
        recipient_token_account: recip2,
        amount: 50,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 250,
    }));
    assert!(runner.apply(Instruction::DirectPay {
        caller: agent1,
        agent: agent1,
        payment_id: 1,
        mint,
        recipient_token_account: recip1,
        amount: 100,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 250,
    }));
    assert!(!runner.apply(Instruction::DirectPay {
        caller: agent1,
        agent: agent1,
        payment_id: 1,
        mint,
        recipient_token_account: recip1,
        amount: 10,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 250,
    }));

    // Reserve session expiry boundaries (now == expiresAt, now > expiresAt, valid).
    assert!(!runner.apply(Instruction::ReserveSession {
        caller: agent1,
        agent: agent1,
        session_id: 10,
        maximum: 200,
        expires_at: 500,
        now: 500,
        session_bump: 249,
    }));
    assert!(!runner.apply(Instruction::ReserveSession {
        caller: agent1,
        agent: agent1,
        session_id: 10,
        maximum: 200,
        expires_at: 499,
        now: 500,
        session_bump: 249,
    }));
    assert!(runner.apply(Instruction::ReserveSession {
        caller: agent1,
        agent: agent1,
        session_id: 10,
        maximum: 200,
        expires_at: 500,
        now: 499,
        session_bump: 249,
    }));

    // Open a second session before revocation to test both settle and close after revoke,
    // plus SessionIdAlreadyUsed, GrantLimitExceeded, SessionNotFound, and GrantNotFound.
    assert!(!runner.apply(Instruction::ReserveSession {
        caller: agent1,
        agent: agent1,
        session_id: 10,
        maximum: 50,
        expires_at: 600,
        now: 499,
        session_bump: 248,
    }));
    assert!(!runner.apply(Instruction::ReserveSession {
        caller: agent1,
        agent: agent1,
        session_id: 12,
        maximum: 201,
        expires_at: 600,
        now: 499,
        session_bump: 248,
    }));
    assert!(!runner.apply(Instruction::SettleSession {
        caller: agent1,
        agent: agent1,
        session_id: 999,
        mint,
        recipient_token_account: recip1,
        amount: 10,
        now: 499,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(!runner.apply(Instruction::RevokeAgent {
        caller: owner,
        agent: agent2,
    }));
    assert!(runner.apply(Instruction::ReserveSession {
        caller: agent1,
        agent: agent1,
        session_id: 11,
        maximum: 100,
        expires_at: 600,
        now: 499,
        session_bump: 248,
    }));

    // Revoke agent1 (twice for idempotency).
    assert!(runner.apply(Instruction::RevokeAgent {
        caller: owner,
        agent: agent1,
    }));
    assert!(runner.apply(Instruction::RevokeAgent {
        caller: owner,
        agent: agent1,
    }));

    // GrantInactive MUST fire BEFORE PaymentIdAlreadyUsed and SessionIdAlreadyUsed!
    assert!(!runner.apply(Instruction::DirectPay {
        caller: agent1,
        agent: agent1,
        payment_id: 1,
        mint,
        recipient_token_account: recip1,
        amount: 10,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 250,
    }));
    assert!(!runner.apply(Instruction::ReserveSession {
        caller: agent1,
        agent: agent1,
        session_id: 10,
        maximum: 50,
        expires_at: 900,
        now: 500,
        session_bump: 247,
    }));

    // Settle session 10 after revoke: exact boundary now == expiresAt fails, exceeds max fails,
    // now == expiresAt - 1 partial capture succeeds, second settle fails SessionNotOpen.
    assert!(!runner.apply(Instruction::SettleSession {
        caller: agent1,
        agent: agent1,
        session_id: 10,
        mint,
        recipient_token_account: recip1,
        amount: 150,
        now: 500,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(!runner.apply(Instruction::SettleSession {
        caller: agent1,
        agent: agent1,
        session_id: 10,
        mint,
        recipient_token_account: recip1,
        amount: 201,
        now: 499,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(runner.apply(Instruction::SettleSession {
        caller: agent1,
        agent: agent1,
        session_id: 10,
        mint,
        recipient_token_account: recip1,
        amount: 140,
        now: 499,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(!runner.apply(Instruction::SettleSession {
        caller: agent1,
        agent: agent1,
        session_id: 10,
        mint,
        recipient_token_account: recip1,
        amount: 10,
        now: 499,
        token_program: TokenProgram::LegacySpl,
    }));

    // Close session 11 after revoke: bystander before expiry fails Unauthorized,
    // bystander at exact now == expiresAt succeeds, second close fails SessionNotOpen.
    assert!(!runner.apply(Instruction::CloseSession {
        caller: attacker,
        agent: agent1,
        session_id: 11,
        now: 599,
    }));
    assert!(runner.apply(Instruction::CloseSession {
        caller: attacker,
        agent: agent1,
        session_id: 11,
        now: 600,
    }));
    assert!(!runner.apply(Instruction::CloseSession {
        caller: attacker,
        agent: agent1,
        session_id: 11,
        now: 599,
    }));

    // Stray deposit (0 and positive) + withdraw unreserved (exceeding liquidity vs exact).
    assert!(runner.apply(Instruction::StrayDeposit { amount: 0 }));
    assert!(runner.apply(Instruction::StrayDeposit { amount: 240 }));
    assert!(!runner.apply(Instruction::StrayDeposit { amount: u64::MAX }));
    assert!(!runner.apply(Instruction::WithdrawUnreserved {
        caller: owner,
        mint,
        amount: 601,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(runner.apply(Instruction::WithdrawUnreserved {
        caller: owner,
        mint,
        amount: 600,
        token_program: TokenProgram::LegacySpl,
    }));

    // OrgLimitExceeded with a second active grant that has higher individual limit than remaining org cap.
    assert!(runner.apply(Instruction::Deposit {
        caller: owner,
        mint,
        amount: 900,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(runner.apply(Instruction::GrantAgent {
        caller: owner,
        agent: agent2,
        recipient_token_account: recip2,
        recipient_mint: mint,
        token_program: TokenProgram::LegacySpl,
        grant_limit: 900,
        bump: 251,
    }));
    assert!(!runner.apply(Instruction::DirectPay {
        caller: agent2,
        agent: agent2,
        payment_id: 77,
        mint,
        recipient_token_account: recip2,
        amount: 800,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 250,
    }));

    // Tight u64::MAX cap boundary test (OrgLimitExceeded vs ArithmeticOverflow).
    runner.reset();
    assert!(runner.apply(Instruction::InitializePolicy {
        owner,
        policy_id: u64::MAX,
        mint,
        vault,
        lifetime_limit: u64::MAX,
        token_program: TokenProgram::LegacySpl,
        bump: 255,
    }));
    assert!(runner.apply(Instruction::Deposit {
        caller: owner,
        mint,
        amount: u64::MAX,
        token_program: TokenProgram::LegacySpl,
    }));
    assert!(runner.apply(Instruction::GrantAgent {
        caller: owner,
        agent: agent2,
        recipient_token_account: recip2,
        recipient_mint: mint,
        token_program: TokenProgram::LegacySpl,
        grant_limit: u64::MAX,
        bump: 255,
    }));
    assert!(runner.apply(Instruction::DirectPay {
        caller: agent2,
        agent: agent2,
        payment_id: u64::MAX,
        mint,
        recipient_token_account: recip2,
        amount: u64::MAX - 5,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 255,
    }));
    assert!(!runner.apply(Instruction::DirectPay {
        caller: agent2,
        agent: agent2,
        payment_id: 2,
        mint,
        recipient_token_account: recip2,
        amount: 10,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 255,
    }));
    assert!(runner.apply(Instruction::DirectPay {
        caller: agent2,
        agent: agent2,
        payment_id: 2,
        mint,
        recipient_token_account: recip2,
        amount: 5,
        token_program: TokenProgram::LegacySpl,
        receipt_bump: 255,
    }));
}

#[test]
fn differential_lean_vs_rust_equivalence() {
    let bin_path = match std::env::var("SPENDING_AUTHORITY_LEAN_BIN") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => {
            println!("differential_lean SKIP: SPENDING_AUTHORITY_LEAN_BIN is not set");
            return;
        }
    };

    let mut runner = DiffRunner::new(&bin_path);
    run_targeted_edge_suite(&mut runner);

    let owner = pk_from_id(1);
    let mint = pk_from_id(100);
    let wrong_mint = pk_from_id(101);
    let vault = pk_from_id(200);
    let attacker = pk_from_id(99);
    let agents = [
        pk_from_id(10),
        pk_from_id(11),
        pk_from_id(12),
        pk_from_id(13),
    ];
    let recips = [
        pk_from_id(301),
        pk_from_id(302),
        pk_from_id(303),
        pk_from_id(304),
    ];

    let seeds: u64 = 20;
    let steps_per_seed: usize = 125;

    for seed in 1..=seeds {
        runner.reset();
        let mut rng = Rng::new(seed);
        let mut now: i64 = 1_000;
        let org_limit = 400 + rng.range(4_000);

        assert!(runner.apply(Instruction::InitializePolicy {
            owner,
            policy_id: seed,
            mint,
            vault,
            lifetime_limit: org_limit,
            token_program: TokenProgram::LegacySpl,
            bump: 254,
        }));
        assert!(runner.apply(Instruction::Deposit {
            caller: owner,
            mint,
            amount: 500 + rng.range(3_000),
            token_program: TokenProgram::LegacySpl,
        }));

        for _ in 0..steps_per_seed {
            let dt = (rng.range(35) as i64) - 5;
            now = now.saturating_add(dt);

            let idx = (rng.range(agents.len() as u64)) as usize;
            let agent = agents[idx];
            let recip = if rng.range(10) == 0 {
                recips[(idx + 1) % recips.len()]
            } else {
                recips[idx]
            };
            let caller_agent = if rng.range(12) == 0 { attacker } else { agent };
            let caller_owner = if rng.range(12) == 0 { attacker } else { owner };
            let use_mint = if rng.range(14) == 0 { wrong_mint } else { mint };
            let tp = match rng.range(18) {
                0 => TokenProgram::Token2022,
                1 => TokenProgram::Other(pk_from_id(77)),
                _ => TokenProgram::LegacySpl,
            };

            let ix = match rng.range(10) {
                0 => Instruction::InitializePolicy {
                    owner,
                    policy_id: seed + 1,
                    mint,
                    vault,
                    lifetime_limit: 500,
                    token_program: tp,
                    bump: 254,
                },
                1 => Instruction::Deposit {
                    caller: caller_owner,
                    mint: use_mint,
                    amount: match rng.range(8) {
                        0 => 0,
                        1 => u64::MAX,
                        _ => 1 + rng.range(400),
                    },
                    token_program: tp,
                },
                2 => Instruction::GrantAgent {
                    caller: caller_owner,
                    agent,
                    recipient_token_account: if rng.range(12) == 0 {
                        vault
                    } else {
                        recips[idx]
                    },
                    recipient_mint: use_mint,
                    token_program: tp,
                    grant_limit: if rng.range(10) == 0 {
                        0
                    } else {
                        100 + rng.range(org_limit)
                    },
                    bump: 252,
                },
                3 => Instruction::DirectPay {
                    caller: caller_agent,
                    agent,
                    payment_id: rng.range(20),
                    mint: use_mint,
                    recipient_token_account: recip,
                    amount: match rng.range(10) {
                        0 => 0,
                        1 => u64::MAX,
                        _ => 1 + rng.range(300),
                    },
                    token_program: tp,
                    receipt_bump: 250,
                },
                4 => Instruction::ReserveSession {
                    caller: caller_agent,
                    agent,
                    session_id: rng.range(18),
                    maximum: match rng.range(10) {
                        0 => 0,
                        1 => u64::MAX,
                        _ => 1 + rng.range(300),
                    },
                    expires_at: now.saturating_add((rng.range(40) as i64) - 8),
                    now,
                    session_bump: 249,
                },
                5 => {
                    let open_sessions: Vec<_> = runner
                        .state
                        .sessions
                        .iter()
                        .filter(|s| s.status == SessionStatus::Open)
                        .cloned()
                        .collect();
                    if !open_sessions.is_empty() && rng.range(4) != 0 {
                        let pick = &open_sessions[(rng.range(open_sessions.len() as u64)) as usize];
                        let pick_recip = runner
                            .state
                            .find_grant(&pick.grant)
                            .map(|g| g.recipient_token_account)
                            .unwrap_or(recip);
                        let settle_now = match rng.range(5) {
                            0 => pick.expires_at,
                            1 => pick.expires_at.saturating_add(1),
                            _ => pick.expires_at.saturating_sub(1),
                        };
                        let amt = match rng.range(6) {
                            0 => 0,
                            1 => pick.maximum.saturating_add(1),
                            2 => pick.maximum,
                            _ => 1 + rng.range(pick.maximum),
                        };
                        Instruction::SettleSession {
                            caller: if rng.range(10) == 0 {
                                attacker
                            } else {
                                pick.grant.agent
                            },
                            agent: pick.grant.agent,
                            session_id: pick.session_id,
                            mint: use_mint,
                            recipient_token_account: if rng.range(10) == 0 {
                                vault
                            } else {
                                pick_recip
                            },
                            amount: amt,
                            now: settle_now,
                            token_program: tp,
                        }
                    } else {
                        Instruction::SettleSession {
                            caller: caller_agent,
                            agent,
                            session_id: rng.range(18),
                            mint: use_mint,
                            recipient_token_account: recip,
                            amount: 1 + rng.range(200),
                            now,
                            token_program: tp,
                        }
                    }
                }
                6 => Instruction::RevokeAgent {
                    caller: caller_owner,
                    agent,
                },
                7 => {
                    let open_sessions: Vec<_> = runner
                        .state
                        .sessions
                        .iter()
                        .filter(|s| s.status == SessionStatus::Open)
                        .cloned()
                        .collect();
                    if !open_sessions.is_empty() && rng.range(4) != 0 {
                        let pick = &open_sessions[(rng.range(open_sessions.len() as u64)) as usize];
                        let close_caller = match rng.range(3) {
                            0 => owner,
                            1 => attacker,
                            _ => pick.grant.agent,
                        };
                        let close_now = match rng.range(3) {
                            0 => pick.expires_at.saturating_sub(1),
                            1 => pick.expires_at,
                            _ => pick.expires_at.saturating_add(5),
                        };
                        Instruction::CloseSession {
                            caller: close_caller,
                            agent: pick.grant.agent,
                            session_id: pick.session_id,
                            now: close_now,
                        }
                    } else {
                        Instruction::CloseSession {
                            caller: caller_owner,
                            agent,
                            session_id: rng.range(18),
                            now,
                        }
                    }
                }
                8 => {
                    let unreserved = runner
                        .state
                        .policy
                        .as_ref()
                        .map(|p| runner.state.vault_balance.saturating_sub(p.reserved))
                        .unwrap_or(0);
                    let amt = match rng.range(5) {
                        0 => 0,
                        1 => unreserved.saturating_add(1),
                        _ => 1 + rng.range(unreserved.saturating_add(1)),
                    };
                    Instruction::WithdrawUnreserved {
                        caller: caller_owner,
                        mint: use_mint,
                        amount: amt,
                        token_program: tp,
                    }
                }
                _ => Instruction::StrayDeposit {
                    amount: match rng.range(8) {
                        0 => 0,
                        1 => u64::MAX,
                        _ => 1 + rng.range(500),
                    },
                },
            };

            runner.apply(ix);
        }
    }

    assert!(
        runner.step_count >= 2_000,
        "expected >= 2000 differential steps, got {}",
        runner.step_count
    );
    assert!(runner.ok_count > 0);
    assert!(runner.err_count > 0);
    for (idx, count) in runner.kind_ok.iter().enumerate() {
        assert!(
            *count > 0,
            "instruction kind {idx} never succeeded during differential run"
        );
    }
    let required_errs = [
        "PolicyAlreadyInitialized",
        "PolicyNotInitialized",
        "UnsupportedTokenProgram",
        "InvalidMint",
        "InvalidLimit",
        "InvalidAmount",
        "Unauthorized",
        "InvalidRecipient",
        "GrantAlreadyExists",
        "GrantNotFound",
        "GrantInactive",
        "PaymentIdAlreadyUsed",
        "SessionIdAlreadyUsed",
        "SessionNotFound",
        "SessionNotOpen",
        "InvalidExpiry",
        "SessionExpired",
        "ExceedsSessionMaximum",
        "OrgLimitExceeded",
        "GrantLimitExceeded",
        "InsufficientUnreservedLiquidity",
        "ArithmeticOverflow",
    ];
    for err_name in required_errs {
        assert!(
            runner.distinct_errs.contains(err_name),
            "reachable error variant '{err_name}' was never exercised in differential run"
        );
    }
    println!(
        "differential_lean PASS: steps={}, ok={}, err={}, distinct_errs={}, resets={}, kind_ok={:?}",
        runner.step_count,
        runner.ok_count,
        runner.err_count,
        runner.distinct_errs.len(),
        runner.resets,
        runner.kind_ok
    );
    runner.finish();
}
