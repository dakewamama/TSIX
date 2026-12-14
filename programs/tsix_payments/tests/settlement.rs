use std::str::FromStr;

use anchor_lang::{
    prelude::{AccountDeserialize, Clock, Pubkey},
    solana_program::{instruction::Instruction, system_program},
    AnchorDeserialize, Discriminator, InstructionData, ToAccountMetas,
};
use anchor_spl::token;
use litesvm::{
    types::{FailedTransactionMetadata, TransactionMetadata},
    LiteSVM,
};
use solana_keypair::Keypair;
use solana_message::{Message, VersionedMessage};
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use tsix_payments::{accounts, instruction, IntentPaid, IntentStatus, PaymentIntent};

const INTENT_ID: [u8; 16] = [7; 16];
const GROSS: u64 = 30;

struct Fixture {
    svm: LiteSVM,
    admin: Keypair,
    merchant: Keypair,
    payer: Keypair,
    other: Keypair,
    mint: Pubkey,
    config: Pubkey,
    program_data: Pubkey,
    merchant_pda: Pubkey,
    intent: Pubkey,
    reference: Pubkey,
    source: Pubkey,
    other_source: Pubkey,
    destination: Pubkey,
    treasury: Pubkey,
    expires_at: i64,
}

fn pda(seeds: &[&[u8]]) -> Pubkey {
    Pubkey::find_program_address(seeds, &tsix_payments::ID).0
}

fn funded(svm: &mut LiteSVM) -> Keypair {
    let signer = Keypair::new();
    svm.airdrop(&signer.pubkey(), 10_000_000_000).unwrap();
    signer
}

fn program_instruction(accounts: impl ToAccountMetas, data: impl InstructionData) -> Instruction {
    Instruction {
        program_id: tsix_payments::ID,
        accounts: accounts.to_account_metas(None),
        data: data.data(),
    }
}

fn send(
    svm: &mut LiteSVM,
    signer: &Keypair,
    ix: Instruction,
) -> Result<TransactionMetadata, Box<FailedTransactionMetadata>> {
    let message =
        Message::new_with_blockhash(&[ix], Some(&signer.pubkey()), &svm.latest_blockhash());
    let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(message), &[signer]).unwrap();
    svm.send_transaction(tx).map_err(Box::new)
}

fn token_account(svm: &mut LiteSVM, mint: Pubkey, owner: Pubkey, amount: u64) -> Pubkey {
    let address = Pubkey::new_unique();
    let mut account = svm.get_account(&owner).unwrap();
    account.owner = token::ID;
    account.data = vec![0; 165];
    account.data[..32].copy_from_slice(mint.as_ref());
    account.data[32..64].copy_from_slice(owner.as_ref());
    account.data[64..72].copy_from_slice(&amount.to_le_bytes());
    account.data[108] = 1;
    svm.set_account(address, account).unwrap();
    address
}

impl Fixture {
    fn unconfigured() -> Self {
        let mut svm = LiteSVM::new();
        let artifact = include_bytes!(concat!(
            env!("CARGO_TARGET_TMPDIR"),
            "/../deploy/tsix_payments.so"
        ));
        svm.add_program(tsix_payments::ID, artifact).unwrap();
        let admin = funded(&mut svm);
        let merchant = funded(&mut svm);
        let payer = funded(&mut svm);
        let other = funded(&mut svm);
        let program = svm.get_account(&tsix_payments::ID).unwrap();
        let program_data =
            Pubkey::find_program_address(&[tsix_payments::ID.as_ref()], &program.owner).0;
        let mut program_metadata = svm.get_account(&program_data).unwrap();
        // Loader-v3 metadata stores a discriminant, slot and optional upgrade authority before ELF bytes.
        program_metadata.data[12] = 1;
        program_metadata.data[13..45].copy_from_slice(admin.pubkey().as_ref());
        svm.set_account(program_data, program_metadata).unwrap();

        let mint = Pubkey::new_unique();
        let mut mint_account = svm.get_account(&admin.pubkey()).unwrap();
        mint_account.owner = token::ID;
        mint_account.data = vec![0; 82];
        mint_account.data[36..44].copy_from_slice(&200u64.to_le_bytes());
        mint_account.data[44] = 6;
        mint_account.data[45] = 1;
        svm.set_account(mint, mint_account).unwrap();

        let source = token_account(&mut svm, mint, payer.pubkey(), 100);
        let other_source = token_account(&mut svm, mint, other.pubkey(), 100);
        let destination = token_account(&mut svm, mint, merchant.pubkey(), 0);
        let treasury = token_account(&mut svm, mint, admin.pubkey(), 0);
        let config = pda(&[b"config"]);
        let merchant_pda = pda(&[b"merchant", merchant.pubkey().as_ref()]);
        let intent = pda(&[b"intent", merchant_pda.as_ref(), &INTENT_ID]);
        let expires_at = svm.get_sysvar::<Clock>().unix_timestamp + 60;
        Self {
            svm,
            admin,
            merchant,
            payer,
            other,
            mint,
            config,
            program_data,
            merchant_pda,
            intent,
            reference: Pubkey::new_unique(),
            source,
            other_source,
            destination,
            treasury,
            expires_at,
        }
    }

    fn initialize(&self, authority: Pubkey, fee_bps: u16) -> Instruction {
        program_instruction(
            accounts::InitializeConfig {
                authority,
                program: tsix_payments::ID,
                program_data: self.program_data,
                config: self.config,
                mint: self.mint,
                treasury: self.treasury,
                system_program: system_program::ID,
            },
            instruction::InitializeConfig { fee_bps },
        )
    }

    fn open(fee_bps: u16) -> Self {
        let mut fx = Self::unconfigured();
        let ix = fx.initialize(fx.admin.pubkey(), fee_bps);
        send(&mut fx.svm, &fx.admin, ix).unwrap();
        let register = program_instruction(
            accounts::RegisterMerchant {
                authority: fx.merchant.pubkey(),
                config: fx.config,
                destination: fx.destination,
                merchant: fx.merchant_pda,
                system_program: system_program::ID,
            },
            instruction::RegisterMerchant {},
        );
        send(&mut fx.svm, &fx.merchant, register).unwrap();
        let create = fx.create();
        send(&mut fx.svm, &fx.merchant, create).unwrap();
        fx
    }

    fn create(&self) -> Instruction {
        self.create_with(INTENT_ID, GROSS, self.expires_at)
    }

    fn create_with(&self, intent_id: [u8; 16], gross: u64, expires_at: i64) -> Instruction {
        program_instruction(
            accounts::CreateIntent {
                authority: self.merchant.pubkey(),
                config: self.config,
                merchant: self.merchant_pda,
                intent: pda(&[b"intent", self.merchant_pda.as_ref(), &intent_id]),
                system_program: system_program::ID,
            },
            instruction::CreateIntent {
                intent_id,
                gross,
                expires_at,
                reference: self.reference,
            },
        )
    }

    fn pay(&self, payer: Pubkey, source: Pubkey) -> Instruction {
        program_instruction(
            accounts::PayIntent {
                payer,
                config: self.config,
                merchant: self.merchant_pda,
                intent: self.intent,
                mint: self.mint,
                reference: self.reference,
                source,
                destination: self.destination,
                treasury: self.treasury,
                token_program: token::ID,
                event_authority: pda(&[b"__event_authority"]),
                program: tsix_payments::ID,
            },
            instruction::PayIntent {},
        )
    }

    fn cancel(&self, authority: Pubkey) -> Instruction {
        program_instruction(
            accounts::CancelIntent {
                authority,
                merchant: self.merchant_pda,
                intent: self.intent,
            },
            instruction::CancelIntent {},
        )
    }

    fn status(&self) -> IntentStatus {
        self.intent_at(self.intent).status
    }

    fn intent_at(&self, address: Pubkey) -> PaymentIntent {
        let account = self.svm.get_account(&address).unwrap();
        PaymentIntent::try_deserialize(&mut account.data.as_slice()).unwrap()
    }

    fn balances(&self) -> [u64; 4] {
        [
            self.source,
            self.destination,
            self.treasury,
            self.other_source,
        ]
        .map(|key| {
            let account = self.svm.get_account(&key).unwrap();
            u64::from_le_bytes(account.data[64..72].try_into().unwrap())
        })
    }
}

#[test]
fn singleton_initialization_requires_this_programs_upgrade_authority() {
    let mut fx = Fixture::unconfigured();
    let unauthorized = fx.initialize(fx.other.pubkey(), 1_000);
    let error = send(&mut fx.svm, &fx.other, unauthorized).unwrap_err();
    assert!(error
        .meta
        .logs
        .join("\n")
        .contains("WrongBootstrapAuthority"));
    assert!(fx.svm.get_account(&fx.config).is_none());
    let authorized = fx.initialize(fx.admin.pubkey(), 1_000);
    send(&mut fx.svm, &fx.admin, authorized).unwrap();
}

#[test]
fn independently_signed_competitor_cannot_settle_an_already_paid_intent() {
    let mut fx = Fixture::open(1_000);
    let first = fx.pay(fx.payer.pubkey(), fx.source);
    let receipt = send(&mut fx.svm, &fx.payer, first).unwrap();
    assert_eq!(fx.status(), IntentStatus::Paid);
    assert_eq!(fx.balances(), [70, 27, 3, 100]);
    let mut data = receipt
        .inner_instructions
        .iter()
        .flatten()
        .find_map(|inner| {
            inner
                .instruction
                .data
                .strip_prefix(anchor_lang::event::EVENT_IX_TAG_LE)?
                .strip_prefix(IntentPaid::DISCRIMINATOR)
        })
        .expect("settlement event CPI");
    let event = IntentPaid::deserialize(&mut data).unwrap();
    assert_eq!(event.intent, fx.intent);
    assert_eq!(event.reference, fx.reference);
    assert_eq!((event.merchant_amount, event.treasury_amount), (27, 3));
    let second = fx.pay(fx.other.pubkey(), fx.other_source);
    let error = send(&mut fx.svm, &fx.other, second).unwrap_err();
    assert!(error.meta.logs.join("\n").contains("IntentNotOpen"));
    assert_eq!(fx.balances(), [70, 27, 3, 100]);
    fx.svm.expire_blockhash();
    let recreate = fx.create();
    assert!(send(&mut fx.svm, &fx.merchant, recreate).is_err());
    assert_eq!(fx.status(), IntentStatus::Paid);
}

#[test]
fn failed_treasury_transfer_rolls_back_merchant_credit_and_paid_status() {
    let mut fx = Fixture::open(1_000);
    let mut treasury = fx.svm.get_account(&fx.treasury).unwrap();
    treasury.data[108] = 2;
    fx.svm.set_account(fx.treasury, treasury).unwrap();
    let pay = fx.pay(fx.payer.pubkey(), fx.source);
    let error = send(&mut fx.svm, &fx.payer, pay).unwrap_err();
    assert!(error.meta.logs.join("\n").contains("Account is frozen"));
    assert_eq!(fx.status(), IntentStatus::Open);
    assert_eq!(fx.balances(), [100, 0, 0, 100]);
}

#[test]
fn zero_fee_skips_the_treasury_transfer() {
    let mut fx = Fixture::open(0);
    let mut treasury = fx.svm.get_account(&fx.treasury).unwrap();
    treasury.data[108] = 2;
    fx.svm.set_account(fx.treasury, treasury).unwrap();
    let pay = fx.pay(fx.payer.pubkey(), fx.source);
    send(&mut fx.svm, &fx.payer, pay).unwrap();
    assert_eq!(fx.status(), IntentStatus::Paid);
    assert_eq!(fx.balances(), [70, 30, 0, 100]);
}

#[test]
fn a_payment_cannot_substitute_the_registered_destination() {
    let mut fx = Fixture::open(1_000);
    let substitute = token_account(&mut fx.svm, fx.mint, fx.merchant.pubkey(), 0);
    let mut pay = fx.pay(fx.payer.pubkey(), fx.source);
    pay.accounts
        .iter_mut()
        .find(|meta| meta.pubkey == fx.destination)
        .unwrap()
        .pubkey = substitute;
    assert!(send(&mut fx.svm, &fx.payer, pay).is_err());
    assert_eq!(fx.status(), IntentStatus::Open);
    assert_eq!(fx.balances(), [100, 0, 0, 100]);
}

#[test]
fn expiry_and_cancellation_leave_intent_unpayable() {
    let mut fx = Fixture::open(0);
    let wrong_cancel = fx.cancel(fx.other.pubkey());
    assert!(send(&mut fx.svm, &fx.other, wrong_cancel).is_err());
    let mut clock = fx.svm.get_sysvar::<Clock>();
    clock.unix_timestamp = fx.expires_at;
    fx.svm.set_sysvar(&clock);
    let expired = fx.pay(fx.payer.pubkey(), fx.source);
    let error = send(&mut fx.svm, &fx.payer, expired).unwrap_err();
    assert!(error.meta.logs.join("\n").contains("Expired"));
    let cancel = fx.cancel(fx.merchant.pubkey());
    send(&mut fx.svm, &fx.merchant, cancel).unwrap();
    let cancelled = fx.pay(fx.other.pubkey(), fx.other_source);
    let error = send(&mut fx.svm, &fx.other, cancelled).unwrap_err();
    assert!(error.meta.logs.join("\n").contains("IntentNotOpen"));
    assert_eq!(fx.status(), IntentStatus::Cancelled);
    assert_eq!(fx.balances(), [100, 0, 0, 100]);
}

fn logs(error: &FailedTransactionMetadata) -> String {
    error.meta.logs.join("\n")
}

fn replace_account(ix: &mut Instruction, from: Pubkey, to: Pubkey) {
    for meta in ix.accounts.iter_mut().filter(|meta| meta.pubkey == from) {
        meta.pubkey = to;
    }
}

#[test]
fn a_payment_cannot_alias_the_source_or_substitute_the_treasury() {
    let mut fx = Fixture::open(1_000);
    let self_pay = fx.pay(fx.merchant.pubkey(), fx.destination);
    let error = send(&mut fx.svm, &fx.merchant, self_pay).unwrap_err();
    let text = logs(&error);
    assert!(text.contains("ConstraintDuplicateMutableAccount"), "{text}");

    let payer_treasury = token_account(&mut fx.svm, fx.mint, fx.payer.pubkey(), 0);
    let mut pay = fx.pay(fx.payer.pubkey(), fx.source);
    replace_account(&mut pay, fx.treasury, payer_treasury);
    let error = send(&mut fx.svm, &fx.payer, pay).unwrap_err();
    let text = logs(&error);
    assert!(text.contains("AliasedTokenAccounts"), "{text}");

    assert_eq!(fx.status(), IntentStatus::Open);
    assert_eq!(fx.balances(), [100, 0, 0, 100]);
}

#[test]
fn a_payment_rejects_another_mint_and_token_2022() {
    let mut fx = Fixture::open(1_000);
    let other_mint = Pubkey::new_unique();
    let mint_account = fx.svm.get_account(&fx.mint).unwrap();
    fx.svm.set_account(other_mint, mint_account).unwrap();
    let other_mint_source = token_account(&mut fx.svm, other_mint, fx.payer.pubkey(), 100);
    let mut pay = fx.pay(fx.payer.pubkey(), other_mint_source);
    replace_account(&mut pay, fx.mint, other_mint);
    let error = send(&mut fx.svm, &fx.payer, pay).unwrap_err();
    let text = logs(&error);
    assert!(text.contains("WrongMint"), "{text}");

    let token_2022 = Pubkey::from_str("TokenzQdBNbLqP5VEhdkAS6EtFo4ZDK3jJnSA9W1g8b").unwrap();
    let mut pay = fx.pay(fx.payer.pubkey(), fx.source);
    replace_account(&mut pay, token::ID, token_2022);
    let error = send(&mut fx.svm, &fx.payer, pay).unwrap_err();
    let text = logs(&error);
    assert!(text.contains("InvalidProgramId"), "{text}");

    assert_eq!(fx.status(), IntentStatus::Open);
    assert_eq!(fx.balances(), [100, 0, 0, 100]);
}

#[test]
fn fee_split_uses_checked_math_at_the_u64_boundary() {
    let mut fx = Fixture::open(9_999);
    let id = [9; 16];
    let create = fx.create_with(id, u64::MAX, fx.expires_at);
    send(&mut fx.svm, &fx.merchant, create).unwrap();
    let intent = fx.intent_at(pda(&[b"intent", fx.merchant_pda.as_ref(), &id]));
    assert_eq!(intent.gross, 18_446_744_073_709_551_615);
    assert_eq!(intent.fee, 18_444_899_399_302_180_659);
    assert_eq!(intent.gross - intent.fee, 1_844_674_407_370_956);

    let pay = fx.pay(fx.payer.pubkey(), fx.source);
    send(&mut fx.svm, &fx.payer, pay).unwrap();
    assert_eq!(fx.balances(), [70, 1, 29, 100]);
}

#[test]
fn creation_rejects_zero_amounts_and_past_deadlines() {
    let mut fx = Fixture::open(1_000);
    let zero = fx.create_with([1; 16], 0, fx.expires_at);
    let error = send(&mut fx.svm, &fx.merchant, zero).unwrap_err();
    let text = logs(&error);
    assert!(text.contains("ZeroAmount"), "{text}");
    let now = fx.svm.get_sysvar::<Clock>().unix_timestamp;
    let stale = fx.create_with([2; 16], GROSS, now);
    let error = send(&mut fx.svm, &fx.merchant, stale).unwrap_err();
    let text = logs(&error);
    assert!(text.contains("Expired"), "{text}");
    for id in [[1; 16], [2; 16]] {
        assert!(fx
            .svm
            .get_account(&pda(&[b"intent", fx.merchant_pda.as_ref(), &id]))
            .is_none());
    }
}
