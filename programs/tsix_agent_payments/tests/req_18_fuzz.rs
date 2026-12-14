//! REQ-18: the program never records a completed payment without its transfer.
//!
//! Seeded, dependency-free sequence fuzzing over registrations, payments,
//! replays, invalid terms and transfers the token program refuses (frozen
//! accounts). After every transaction the test checks:
//! - a failed transaction creates no receipt and moves no tokens;
//! - a successful payment creates exactly one receipt, and the recorded amount
//!   moved from the recorded source to the recorded destination.
//!
//! `TSIX_FUZZ_SEEDS` and `TSIX_FUZZ_STEPS` scale the run (defaults 8 and 150).

mod common;

use {
    anchor_lang::prelude::Pubkey, common::*, solana_keypair::Keypair, solana_signer::Signer,
    std::collections::HashMap, tsix_agent_payments::TEST_MINT,
};

const PAYMENT_IDS: u8 = 6;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

struct World {
    fx: Fixture,
    owners: Vec<Keypair>,
    agents: Vec<Keypair>,
    merchants: Vec<Keypair>,
    /// Token accounts of the test mint, keyed by holder.
    accounts: HashMap<Pubkey, Pubkey>,
}

impl World {
    fn new() -> Self {
        let mut fx = Fixture::unregistered();
        let owners: Vec<Keypair> = (0..2).map(|_| fx.new_funded_keypair()).collect();
        let agents: Vec<Keypair> = (0..3).map(|_| fx.new_funded_keypair()).collect();
        let merchants: Vec<Keypair> = (0..2).map(|_| fx.new_funded_keypair()).collect();
        let mut accounts = HashMap::new();
        for o in &owners {
            accounts.insert(
                o.pubkey(),
                fx.create_token_account(TEST_MINT, o.pubkey(), 1_000),
            );
        }
        for m in &merchants {
            accounts.insert(
                m.pubkey(),
                fx.create_token_account(TEST_MINT, m.pubkey(), 0),
            );
        }
        Self {
            fx,
            owners,
            agents,
            merchants,
            accounts,
        }
    }

    fn receipt_addresses(&self) -> Vec<Pubkey> {
        self.owners
            .iter()
            .flat_map(|o| {
                (0..PAYMENT_IDS).map(move |i| Fixture::receipt_address(&o.pubkey(), &[i; 16]))
            })
            .collect()
    }

    fn snapshot(&self) -> (Vec<Pubkey>, HashMap<Pubkey, u64>) {
        let receipts = self
            .receipt_addresses()
            .into_iter()
            .filter(|r| self.fx.receipt(r).is_some())
            .collect();
        let balances = self
            .accounts
            .values()
            .map(|a| (*a, self.fx.balance(*a)))
            .collect();
        (receipts, balances)
    }

    /// Runs one random operation. Returns whether a payment succeeded, or
    /// `None` when the operation was not a payment.
    fn step(&mut self, rng: &mut Rng) -> Option<bool> {
        match rng.below(10) {
            0..=2 => {
                let owner = rng.pick(&self.owners).insecure_clone();
                let agent = if rng.chance(10) {
                    owner.pubkey()
                } else {
                    rng.pick(&self.agents).pubkey()
                };
                let _ = self.fx.register(&owner, agent);
                None
            }
            3 => {
                let account = *rng.pick(&self.accounts.values().copied().collect::<Vec<_>>());
                if rng.chance(50) {
                    self.fx.freeze(account);
                }
                None
            }
            _ => {
                let p = self.random_payment(rng);
                let owner = self
                    .owners
                    .iter()
                    .find(|o| o.pubkey() == p.owner)
                    .unwrap()
                    .insecure_clone();
                let agent = self
                    .agents
                    .iter()
                    .find(|a| a.pubkey() == p.agent)
                    .unwrap()
                    .insecure_clone();
                let signers: Vec<&Keypair> = match rng.below(20) {
                    0 => vec![&owner],
                    1 => vec![&agent],
                    _ => vec![&owner, &agent],
                };
                Some(self.check_payment(&p, &signers))
            }
        }
    }

    fn random_payment(&self, rng: &mut Rng) -> Payment {
        let owner = rng.pick(&self.owners).pubkey();
        let agent = rng.pick(&self.agents).pubkey();
        let merchant = if rng.chance(5) {
            owner
        } else {
            rng.pick(&self.merchants).pubkey()
        };
        let holders: Vec<Pubkey> = self.accounts.keys().copied().collect();
        let source_holder = if rng.chance(10) {
            *rng.pick(&holders)
        } else {
            owner
        };
        let destination_holder = if rng.chance(10) {
            *rng.pick(&holders)
        } else {
            merchant
        };
        let now = self.fx.now();
        Payment {
            owner,
            agent,
            registration: Fixture::registration_address(&owner, &agent),
            payment_id: [rng.below(PAYMENT_IDS as u64) as u8; 16],
            merchant,
            amount: rng.below(400),
            expires_at: if rng.chance(10) {
                now - rng.below(5) as i64
            } else {
                now + 60
            },
            mint: TEST_MINT,
            source: self.accounts[&source_holder],
            destination: self.accounts[&destination_holder],
        }
    }

    fn check_payment(&mut self, p: &Payment, signers: &[&Keypair]) -> bool {
        let (receipts_before, balances_before) = self.snapshot();
        let result = self.fx.pay(p, signers);
        let (receipts_after, balances_after) = self.snapshot();
        let new: Vec<Pubkey> = receipts_after
            .iter()
            .filter(|r| !receipts_before.contains(r))
            .copied()
            .collect();

        if result.is_err() {
            assert!(
                new.is_empty(),
                "failed transaction created receipts {new:?}"
            );
            assert_eq!(
                balances_before, balances_after,
                "failed transaction moved tokens"
            );
            return false;
        }

        assert_eq!(
            new.len(),
            1,
            "successful payment must create exactly one receipt"
        );
        let receipt = self.fx.receipt(&new[0]).unwrap();
        assert_eq!(receipt.amount, p.amount);
        assert_eq!(receipt.destination, p.destination);
        assert_ne!(receipt.source, receipt.destination);
        assert_eq!(
            balances_after[&receipt.source],
            balances_before[&receipt.source] - receipt.amount
        );
        assert_eq!(
            balances_after[&receipt.destination],
            balances_before[&receipt.destination] + receipt.amount
        );
        for (account, before) in &balances_before {
            if *account != receipt.source && *account != receipt.destination {
                assert_eq!(
                    balances_after[account], *before,
                    "unrelated account {account} changed"
                );
            }
        }
        true
    }
}

fn env_or(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[test]
fn req_18_no_receipt_without_matching_transfer() {
    let seeds = env_or("TSIX_FUZZ_SEEDS", 8);
    let steps = env_or("TSIX_FUZZ_STEPS", 150);
    let (mut completed, mut refused) = (0, 0);
    for seed in 1..=seeds {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed);
        let mut world = World::new();
        for _ in 0..steps {
            match world.step(&mut rng) {
                Some(true) => completed += 1,
                Some(false) => refused += 1,
                None => {}
            }
        }
    }
    println!("REQ-18 fuzz: {completed} completed, {refused} refused payments");
    assert!(
        completed > 0,
        "no payment succeeded, so the receipt check never ran"
    );
    assert!(
        refused > 0,
        "no payment was refused, so the rollback check never ran"
    );
}
