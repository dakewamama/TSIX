use spending_engine::{
    step, GrantKey, Instruction, Policy, Pubkey, SessionStatus, TokenProgram, WorldState,
};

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

fn pk(tag: u8) -> Pubkey {
    let mut out = [0u8; 32];
    out[0] = tag;
    out
}

fn assert_policy_immutables(before: &Policy, after: &Policy) {
    assert_eq!(before.owner, after.owner);
    assert_eq!(before.policy_id, after.policy_id);
    assert_eq!(before.mint, after.mint);
    assert_eq!(before.vault, after.vault);
    assert_eq!(before.lifetime_limit, after.lifetime_limit);
    assert_eq!(before.version, after.version);
    assert_eq!(before.bump, after.bump);
}

fn assert_step_invariants(prev: &WorldState, ix: &Instruction) -> (WorldState, bool) {
    let res = step(prev, ix);
    match res {
        Err(_) => {
            assert_eq!(prev.check_well_formed(), Ok(()));
            (prev.clone(), false)
        }
        Ok(next) => {
            assert_eq!(
                next.check_well_formed(),
                Ok(()),
                "invariant violation after {:?}",
                ix
            );
            if let (Some(p0), Some(p1)) = (&prev.policy, &next.policy) {
                assert_policy_immutables(p0, p1);
            }
            // Monotonicity: every terminal session in prev stays identical in next.
            for old_sess in &prev.sessions {
                if old_sess.status != SessionStatus::Open {
                    let cur = next
                        .find_session(&old_sess.key())
                        .expect("terminal session must never disappear");
                    assert_eq!(cur, old_sess, "terminal session mutated");
                }
            }
            // Monotonicity: every receipt in prev stays identical in next.
            for old_rec in &prev.receipts {
                let cur = next
                    .find_receipt(&old_rec.key())
                    .expect("receipt must never disappear");
                assert_eq!(cur, old_rec, "receipt mutated");
            }
            // Monotonicity: every revoked grant stays revoked.
            for old_grant in &prev.grants {
                if !old_grant.active {
                    let cur = next
                        .find_grant(&old_grant.key())
                        .expect("grant must never disappear");
                    assert!(!cur.active, "revoked grant reactivated");
                }
            }
            (next, true)
        }
    }
}

#[test]
fn req_42_stateful_fuzz_preserves_all_six_global_invariants() {
    let seeds: u64 = std::env::var("SPENDING_FUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(64);
    let steps_per_seed: usize = std::env::var("SPENDING_FUZZ_STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(500);

    let owner = pk(1);
    let mint = pk(2);
    let wrong_mint = pk(3);
    let vault = pk(4);
    let attacker = pk(99);
    let agents = [pk(10), pk(11), pk(12), pk(13)];
    let recips = [pk(20), pk(21), pk(22), pk(23)];

    let mut total_steps: usize = 0;
    let mut total_ok: usize = 0;
    let mut kind_ok = [0usize; 10];

    for seed in 1..=seeds {
        let mut rng = Rng::new(seed);
        let mut state = WorldState::empty();
        assert_eq!(state.check_well_formed(), Ok(()));
        let mut now: i64 = 1_000;

        let org_limit = 500 + rng.range(5_000);
        let init_ix = Instruction::InitializePolicy {
            owner,
            policy_id: seed,
            mint,
            vault,
            lifetime_limit: org_limit,
            token_program: TokenProgram::LegacySpl,
            bump: 254,
        };
        let (s1, ok) = assert_step_invariants(&state, &init_ix);
        assert!(ok);
        kind_ok[0] += 1;
        state = s1;

        // Seed initial vault liquidity.
        let dep_ix = Instruction::Deposit {
            caller: owner,
            mint,
            amount: 500 + rng.range(4_000),
            token_program: TokenProgram::LegacySpl,
        };
        let (s2, ok) = assert_step_invariants(&state, &dep_ix);
        assert!(ok);
        kind_ok[1] += 1;
        state = s2;

        for _ in 0..steps_per_seed {
            total_steps += 1;
            // Advance or slightly jitter validator timestamp to test clock skew safety too.
            let dt = (rng.range(40) as i64) - 5;
            now = now.saturating_add(dt);

            let agent_idx = (rng.range(agents.len() as u64)) as usize;
            let agent = agents[agent_idx];
            let recip = if rng.range(10) == 0 {
                recips[(agent_idx + 1) % recips.len()]
            } else {
                recips[agent_idx]
            };
            let caller_agent = if rng.range(12) == 0 { attacker } else { agent };
            let caller_owner = if rng.range(12) == 0 { attacker } else { owner };
            let use_mint = if rng.range(16) == 0 { wrong_mint } else { mint };
            let tp = match rng.range(20) {
                0 => TokenProgram::Token2022,
                1 => TokenProgram::Other(pk(77)),
                _ => TokenProgram::LegacySpl,
            };

            let kind = rng.range(10) as usize;
            let ix = match kind {
                0 => Instruction::InitializePolicy {
                    owner,
                    policy_id: seed + 1,
                    mint,
                    vault,
                    lifetime_limit: 1000,
                    token_program: tp,
                    bump: 254,
                },
                1 => Instruction::Deposit {
                    caller: caller_owner,
                    mint: use_mint,
                    amount: match rng.range(8) {
                        0 => 0,
                        1 => u64::MAX,
                        _ => 1 + rng.range(500),
                    },
                    token_program: tp,
                },
                2 => {
                    // Oversubscribe grant limits deliberately relative to org_limit.
                    let grant_limit = match rng.range(10) {
                        0 => 0,
                        _ => 100 + rng.range(org_limit),
                    };
                    let grant_recip = if rng.range(15) == 0 {
                        vault
                    } else {
                        recips[agent_idx]
                    };
                    Instruction::GrantAgent {
                        caller: caller_owner,
                        agent,
                        recipient_token_account: grant_recip,
                        recipient_mint: use_mint,
                        token_program: tp,
                        grant_limit,
                        bump: 253,
                    }
                }
                3 => Instruction::DirectPay {
                    caller: caller_agent,
                    agent,
                    payment_id: rng.range(24),
                    mint: use_mint,
                    recipient_token_account: recip,
                    amount: match rng.range(10) {
                        0 => 0,
                        1 => u64::MAX,
                        _ => 1 + rng.range(350),
                    },
                    token_program: tp,
                    receipt_bump: 250,
                },
                4 => {
                    let expires_delta = (rng.range(60) as i64) - 10;
                    Instruction::ReserveSession {
                        caller: caller_agent,
                        agent,
                        session_id: rng.range(20),
                        maximum: match rng.range(10) {
                            0 => 0,
                            1 => u64::MAX,
                            _ => 1 + rng.range(350),
                        },
                        expires_at: now.saturating_add(expires_delta),
                        now,
                        session_bump: 249,
                    }
                }
                5 => {
                    // Pick an existing open session most of the time to exercise settlement deeply.
                    let open_sessions: Vec<_> = state
                        .sessions
                        .iter()
                        .filter(|s| s.status == SessionStatus::Open)
                        .collect();
                    if !open_sessions.is_empty() && rng.range(4) != 0 {
                        let pick = open_sessions[(rng.range(open_sessions.len() as u64)) as usize];
                        let pick_agent = pick.grant.agent;
                        let pick_recip = state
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
                                pick_agent
                            },
                            agent: pick_agent,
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
                            session_id: rng.range(20),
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
                    let open_sessions: Vec<_> = state
                        .sessions
                        .iter()
                        .filter(|s| s.status == SessionStatus::Open)
                        .collect();
                    if !open_sessions.is_empty() && rng.range(4) != 0 {
                        let pick = open_sessions[(rng.range(open_sessions.len() as u64)) as usize];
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
                            session_id: rng.range(20),
                            now,
                        }
                    }
                }
                8 => {
                    let unreserved = state
                        .policy
                        .as_ref()
                        .map(|p| state.vault_balance.saturating_sub(p.reserved))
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
                        _ => 1 + rng.range(600),
                    },
                },
            };

            let (next, ok) = assert_step_invariants(&state, &ix);
            if ok {
                total_ok += 1;
                kind_ok[kind] += 1;
            }
            state = next;
        }
    }

    // Non-vacuity check: every single instruction kind (all 10) succeeded during fuzzing.
    for (idx, count) in kind_ok.iter().enumerate() {
        assert!(
            *count > 0,
            "transition kind {} never succeeded during fuzz campaign",
            idx
        );
    }
    println!(
        "stateful_fuzz PASS: seeds={}, total_steps={}, ok_transitions={}, kind_ok={:?}",
        seeds, total_steps, total_ok, kind_ok
    );
}

#[test]
fn stateful_fuzz_u64_max_boundary_stress() {
    let owner = pk(1);
    let mint = pk(2);
    let vault = pk(4);
    let agent = pk(10);
    let recip = pk(20);

    let mut state = WorldState::empty();
    let init = Instruction::InitializePolicy {
        owner,
        policy_id: u64::MAX,
        mint,
        vault,
        lifetime_limit: u64::MAX,
        token_program: TokenProgram::LegacySpl,
        bump: 255,
    };
    let (s, ok) = assert_step_invariants(&state, &init);
    assert!(ok);
    state = s;

    let grant = Instruction::GrantAgent {
        caller: owner,
        agent,
        recipient_token_account: recip,
        recipient_mint: mint,
        token_program: TokenProgram::LegacySpl,
        grant_limit: u64::MAX,
        bump: 255,
    };
    let (s, ok) = assert_step_invariants(&state, &grant);
    assert!(ok);
    state = s;

    let edge_amounts = [
        0u64,
        1,
        2,
        u64::MAX / 2,
        u64::MAX / 2 + 1,
        u64::MAX - 1,
        u64::MAX,
    ];
    let mut rng = Rng::new(0xDEAD_BEEF);
    for i in 0..2_000u64 {
        let amt = edge_amounts[(rng.range(edge_amounts.len() as u64)) as usize];
        let ix = match rng.range(7) {
            0 => Instruction::Deposit {
                caller: owner,
                mint,
                amount: amt,
                token_program: TokenProgram::LegacySpl,
            },
            1 => Instruction::StrayDeposit { amount: amt },
            2 => Instruction::DirectPay {
                caller: agent,
                agent,
                payment_id: i,
                mint,
                recipient_token_account: recip,
                amount: amt,
                token_program: TokenProgram::LegacySpl,
                receipt_bump: 255,
            },
            3 => Instruction::ReserveSession {
                caller: agent,
                agent,
                session_id: i,
                maximum: amt,
                expires_at: i64::MAX,
                now: i64::MIN,
                session_bump: 255,
            },
            4 => {
                if let Some(open) = state
                    .sessions
                    .iter()
                    .find(|s| s.status == SessionStatus::Open)
                {
                    Instruction::SettleSession {
                        caller: agent,
                        agent,
                        session_id: open.session_id,
                        mint,
                        recipient_token_account: recip,
                        amount: if amt > open.maximum {
                            open.maximum
                        } else {
                            amt
                        },
                        now: i64::MAX - 1,
                        token_program: TokenProgram::LegacySpl,
                    }
                } else {
                    Instruction::StrayDeposit { amount: 1 }
                }
            }
            5 => {
                if let Some(open) = state
                    .sessions
                    .iter()
                    .find(|s| s.status == SessionStatus::Open)
                {
                    Instruction::CloseSession {
                        caller: owner,
                        agent,
                        session_id: open.session_id,
                        now: 0,
                    }
                } else {
                    Instruction::Deposit {
                        caller: owner,
                        mint,
                        amount: 1,
                        token_program: TokenProgram::LegacySpl,
                    }
                }
            }
            _ => Instruction::WithdrawUnreserved {
                caller: owner,
                mint,
                amount: amt,
                token_program: TokenProgram::LegacySpl,
            },
        };
        let (next, _) = assert_step_invariants(&state, &ix);
        state = next;
    }

    let gk = GrantKey {
        policy: state.policy.as_ref().unwrap().key(),
        agent,
    };
    assert!(state.find_grant(&gk).is_some());
    assert_eq!(state.check_well_formed(), Ok(()));
}

#[test]
fn stateful_fuzz_rt_07_heavy_stray_deposits() {
    let owner = pk(1);
    let mint = pk(2);
    let vault = pk(4);
    let agents = [pk(10), pk(11), pk(12)];
    let recips = [pk(20), pk(21), pk(22)];
    let org_cap = 1_000u64;

    let mut state = WorldState::empty();
    let (s, ok) = assert_step_invariants(
        &state,
        &Instruction::InitializePolicy {
            owner,
            policy_id: 77,
            mint,
            vault,
            lifetime_limit: org_cap,
            token_program: TokenProgram::LegacySpl,
            bump: 254,
        },
    );
    assert!(ok);
    state = s;

    for (i, (&ag, &rc)) in agents.iter().zip(recips.iter()).enumerate() {
        let (s, ok) = assert_step_invariants(
            &state,
            &Instruction::GrantAgent {
                caller: owner,
                agent: ag,
                recipient_token_account: rc,
                recipient_mint: mint,
                token_program: TokenProgram::LegacySpl,
                grant_limit: 900,
                bump: 250 - i as u8,
            },
        );
        assert!(ok);
        state = s;
    }

    let mut rng = Rng::new(0x0707_0707);
    for step_idx in 0..3_000u64 {
        let idx = (rng.range(3)) as usize;
        let ix = match rng.range(5) {
            0 | 1 => Instruction::StrayDeposit {
                amount: 100 + rng.range(10_000),
            },
            2 => Instruction::DirectPay {
                caller: agents[idx],
                agent: agents[idx],
                payment_id: step_idx,
                mint,
                recipient_token_account: recips[idx],
                amount: 1 + rng.range(250),
                token_program: TokenProgram::LegacySpl,
                receipt_bump: 240,
            },
            3 => Instruction::ReserveSession {
                caller: agents[idx],
                agent: agents[idx],
                session_id: step_idx,
                maximum: 1 + rng.range(250),
                expires_at: 2_000,
                now: 1_000,
                session_bump: 239,
            },
            _ => {
                let unres = state
                    .vault_balance
                    .saturating_sub(state.policy.as_ref().unwrap().reserved);
                Instruction::WithdrawUnreserved {
                    caller: owner,
                    mint,
                    amount: 1 + rng.range(unres.saturating_add(1)),
                    token_program: TokenProgram::LegacySpl,
                }
            }
        };
        let (next, _) = assert_step_invariants(&state, &ix);
        let p = next.policy.as_ref().unwrap();
        assert_eq!(p.lifetime_limit, org_cap);
        assert!(p.spent + p.reserved <= org_cap);
        state = next;
    }
}
