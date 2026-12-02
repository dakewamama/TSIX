//! Shared LiteSVM fixture for the capstone requirement tests (spec "Test fixture").
//!
//! Owner O, registered agent A, merchant M and the build-time test mint T.
//! The source holds 100 base units of T, the destination holds 0, and the
//! default payment is 30 base units with an unused ID and a future expiry.

#![allow(dead_code)]

use {
    anchor_lang::{
        prelude::{AccountDeserialize, Pubkey},
        solana_program::{instruction::Instruction, system_program},
        InstructionData, ToAccountMetas,
    },
    litesvm::LiteSVM,
    solana_keypair::Keypair,
    solana_message::{Message, VersionedMessage},
    solana_signer::Signer,
    solana_transaction::versioned::VersionedTransaction,
    tsix_agent_payments::{AgentRegistration, PaymentReceipt, AGENT_SEED, RECEIPT_SEED, TEST_MINT},
};

pub const SOURCE_START: u64 = 100;
pub const PAYMENT_AMOUNT: u64 = 30;
pub const DECIMALS: u8 = 6;
pub const PAYMENT_ID: [u8; 16] = [7; 16];

const MINT_LEN: usize = 82;
const TOKEN_ACCOUNT_LEN: usize = 165;
const TOKEN_ACCOUNT_STATE_OFFSET: usize = 108;

pub type TxResult = Result<(), String>;

pub struct Fixture {
    pub svm: LiteSVM,
    pub owner: Keypair,
    pub agent: Keypair,
    pub merchant: Keypair,
    pub source: Pubkey,
    pub destination: Pubkey,
}

/// Terms of one `execute_payment` call. Defaults follow the spec fixture.
#[derive(Clone)]
pub struct Payment {
    pub owner: Pubkey,
    pub agent: Pubkey,
    pub registration: Pubkey,
    pub payment_id: [u8; 16],
    pub merchant: Pubkey,
    pub amount: u64,
    pub expires_at: i64,
    pub mint: Pubkey,
    pub source: Pubkey,
    pub destination: Pubkey,
}

impl Fixture {
    /// Spec fixture with A registered for O.
    pub fn new() -> Self {
        let mut fx = Self::unregistered();
        let (owner, agent) = (fx.owner.insecure_clone(), fx.agent.pubkey());
        fx.register(&owner, agent).expect("fixture registration");
        fx
    }

    /// Spec fixture before any registration.
    pub fn unregistered() -> Self {
        let mut svm = LiteSVM::new();
        let bytes = include_bytes!(concat!(
            env!("CARGO_TARGET_TMPDIR"),
            "/../deploy/tsix_agent_payments.so"
        ));
        svm.add_program(tsix_agent_payments::id(), bytes).unwrap();

        let owner = Keypair::new();
        let agent = Keypair::new();
        let merchant = Keypair::new();
        let mut fx = Self {
            svm,
            owner,
            agent,
            merchant,
            source: Pubkey::default(),
            destination: Pubkey::default(),
        };
        for who in [fx.owner.pubkey(), fx.agent.pubkey(), fx.merchant.pubkey()] {
            fx.fund(&who);
        }
        fx.create_mint(TEST_MINT);
        fx.source = fx.create_token_account(TEST_MINT, fx.owner.pubkey(), SOURCE_START);
        fx.destination = fx.create_token_account(TEST_MINT, fx.merchant.pubkey(), 0);
        fx
    }

    pub fn fund(&mut self, who: &Pubkey) {
        self.svm.airdrop(who, 10_000_000_000).unwrap();
    }

    pub fn new_funded_keypair(&mut self) -> Keypair {
        let kp = Keypair::new();
        self.fund(&kp.pubkey());
        kp
    }

    pub fn now(&self) -> i64 {
        self.svm
            .get_sysvar::<anchor_lang::prelude::Clock>()
            .unix_timestamp
    }

    /// Writes an initialized SPL Token mint at `address`.
    pub fn create_mint(&mut self, address: Pubkey) {
        let mut data = vec![0u8; MINT_LEN];
        data[0..4].copy_from_slice(&1u32.to_le_bytes());
        data[4..36].copy_from_slice(Pubkey::new_unique().as_ref());
        data[36..44].copy_from_slice(&u64::MAX.to_le_bytes());
        data[44] = DECIMALS;
        data[45] = 1;
        self.set_token_program_account(address, data);
    }

    /// Writes an initialized SPL Token account and returns its address.
    pub fn create_token_account(&mut self, mint: Pubkey, owner: Pubkey, amount: u64) -> Pubkey {
        let address = Pubkey::new_unique();
        let mut data = vec![0u8; TOKEN_ACCOUNT_LEN];
        data[0..32].copy_from_slice(mint.as_ref());
        data[32..64].copy_from_slice(owner.as_ref());
        data[64..72].copy_from_slice(&amount.to_le_bytes());
        data[TOKEN_ACCOUNT_STATE_OFFSET] = 1;
        self.set_token_program_account(address, data);
        address
    }

    /// Marks a token account frozen so the token program refuses transfers from it.
    pub fn freeze(&mut self, token_account: Pubkey) {
        let mut account = self.svm.get_account(&token_account).unwrap();
        account.data[TOKEN_ACCOUNT_STATE_OFFSET] = 2;
        self.svm.set_account(token_account, account).unwrap();
    }

    fn set_token_program_account(&mut self, address: Pubkey, data: Vec<u8>) {
        // Clone a funded system account as a template to avoid an extra
        // dev-dependency just for the account struct.
        let mut account = self.svm.get_account(&self.owner.pubkey()).unwrap();
        account.lamports = self.svm.minimum_balance_for_rent_exemption(data.len());
        account.data = data;
        account.owner = anchor_spl::token::ID;
        account.executable = false;
        self.svm.set_account(address, account).unwrap();
    }

    pub fn balance(&self, token_account: Pubkey) -> u64 {
        let data = self.svm.get_account(&token_account).unwrap().data;
        u64::from_le_bytes(data[64..72].try_into().unwrap())
    }

    pub fn lamports(&self, address: &Pubkey) -> u64 {
        self.svm
            .get_account(address)
            .map(|a| a.lamports)
            .unwrap_or(0)
    }

    pub fn registration_address(owner: &Pubkey, agent: &Pubkey) -> Pubkey {
        Pubkey::find_program_address(
            &[AGENT_SEED, owner.as_ref(), agent.as_ref()],
            &tsix_agent_payments::id(),
        )
        .0
    }

    pub fn receipt_address(owner: &Pubkey, payment_id: &[u8; 16]) -> Pubkey {
        Pubkey::find_program_address(
            &[RECEIPT_SEED, owner.as_ref(), payment_id.as_ref()],
            &tsix_agent_payments::id(),
        )
        .0
    }

    pub fn registration(&self, address: &Pubkey) -> Option<AgentRegistration> {
        let account = self.svm.get_account(address)?;
        if account.owner != tsix_agent_payments::id() {
            return None;
        }
        AgentRegistration::try_deserialize(&mut &account.data[..]).ok()
    }

    pub fn receipt(&self, address: &Pubkey) -> Option<PaymentReceipt> {
        let account = self.svm.get_account(address)?;
        if account.owner != tsix_agent_payments::id() {
            return None;
        }
        PaymentReceipt::try_deserialize(&mut &account.data[..]).ok()
    }

    pub fn register_ix(owner: Pubkey, agent: Pubkey) -> Instruction {
        Instruction::new_with_bytes(
            tsix_agent_payments::id(),
            &tsix_agent_payments::instruction::RegisterAgent { agent }.data(),
            tsix_agent_payments::accounts::RegisterAgent {
                owner,
                registration: Self::registration_address(&owner, &agent),
                system_program: system_program::ID,
            }
            .to_account_metas(None),
        )
    }

    pub fn register(&mut self, owner: &Keypair, agent: Pubkey) -> TxResult {
        let ix = Self::register_ix(owner.pubkey(), agent);
        self.send(ix, &[owner])
    }

    /// The spec's default payment: 30 base units of T from O to M, signed by O and A.
    pub fn payment(&self) -> Payment {
        let owner = self.owner.pubkey();
        let agent = self.agent.pubkey();
        Payment {
            owner,
            agent,
            registration: Self::registration_address(&owner, &agent),
            payment_id: PAYMENT_ID,
            merchant: self.merchant.pubkey(),
            amount: PAYMENT_AMOUNT,
            expires_at: self.now() + 3_600,
            mint: TEST_MINT,
            source: self.source,
            destination: self.destination,
        }
    }

    pub fn payment_ix(p: &Payment) -> Instruction {
        Instruction::new_with_bytes(
            tsix_agent_payments::id(),
            &tsix_agent_payments::instruction::ExecutePayment {
                payment_id: p.payment_id,
                merchant: p.merchant,
                amount: p.amount,
                expires_at: p.expires_at,
            }
            .data(),
            tsix_agent_payments::accounts::ExecutePayment {
                owner: p.owner,
                agent: p.agent,
                registration: p.registration,
                receipt: Self::receipt_address(&p.owner, &p.payment_id),
                mint: p.mint,
                source: p.source,
                destination: p.destination,
                token_program: anchor_spl::token::ID,
                system_program: system_program::ID,
            }
            .to_account_metas(None),
        )
    }

    /// Submits the payment signed by `signers` only. The owner and agent account
    /// metas are marked as signers only when their keypair is in `signers`, so
    /// a missing signature reaches the program instead of failing client-side.
    pub fn pay(&mut self, p: &Payment, signers: &[&Keypair]) -> TxResult {
        let mut ix = Self::payment_ix(p);
        let signing: Vec<Pubkey> = signers.iter().map(|k| k.pubkey()).collect();
        for meta in ix.accounts.iter_mut().take(2) {
            meta.is_signer = signing.contains(&meta.pubkey);
        }
        self.send(ix, signers)
    }

    /// Sends one instruction with `signers[0]` as fee payer. A fresh blockhash
    /// keeps identical retries from being deduplicated by the runtime.
    pub fn send(&mut self, ix: Instruction, signers: &[&Keypair]) -> TxResult {
        self.svm.expire_blockhash();
        let payer = signers[0].pubkey();
        let msg = Message::new_with_blockhash(&[ix], Some(&payer), &self.svm.latest_blockhash());
        let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(msg), signers)
            .map_err(|e| e.to_string())?;
        self.svm
            .send_transaction(tx)
            .map(|_| ())
            .map_err(|e| format!("{:?}\n{}", e.err, e.meta.logs.join("\n")))
    }
}

/// Custom program error as it appears in a failed transaction.
pub fn custom(code: tsix_agent_payments::error::ErrorCode) -> String {
    format!("Custom({})", u32::from(code))
}

pub fn assert_refused(result: TxResult, expected: &str) {
    match result {
        Ok(()) => panic!("expected refusal `{expected}`, but the transaction succeeded"),
        Err(err) => assert!(err.contains(expected), "expected `{expected}`, got:\n{err}"),
    }
}
