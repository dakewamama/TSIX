use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;

use super::{wire::*, *};
use crate::swig::{self, AccountMeta, Instruction};

const FIXTURES: &str = include_str!("../../tests/fixtures/inspection/fixtures.json");

const PAYER: Address = Address([1; 32]);
const SOURCE: Address = Address([2; 32]);
const DESTINATION: Address = Address([3; 32]);
const MINT: Address = Address([4; 32]);
const AMOUNT: u64 = 2_500_000;

const SWIG_ACCOUNT: Address = Address([0x21; 32]);
const AGENT: Address = Address([0x31; 32]);
const OTHER: Address = Address([0x41; 32]);
const BINDING: SwigBinding = SwigBinding {
    account: SWIG_ACCOUNT,
    role_id: 1,
    authority: AGENT,
};

struct Case {
    name: String,
    wire: Vec<u8>,
    intent: PaymentIntent,
    policy: PolicySnapshot,
    expected: Value,
}

fn address(value: &Value) -> Address {
    let text = value.as_str().expect("address string");
    let bytes = bs58::decode(text).into_vec().expect("base58 address");
    Address(bytes.try_into().expect("32-byte address"))
}

fn amount(value: &Value) -> u64 {
    value
        .as_str()
        .expect("amount is a decimal string")
        .parse()
        .expect("u64 amount")
}

fn bytes(value: &Value) -> Vec<u8> {
    STANDARD
        .decode(value.as_str().expect("base64 string"))
        .expect("base64")
}

fn indexes(value: &Value) -> Vec<u8> {
    value
        .as_array()
        .expect("index array")
        .iter()
        .map(|i| u8::try_from(i.as_u64().expect("index")).expect("u8 index"))
        .collect()
}

fn small(value: &Value) -> u8 {
    u8::try_from(value.as_u64().expect("integer")).expect("u8")
}

fn cases() -> Vec<Case> {
    let root: Value = serde_json::from_str(FIXTURES).expect("fixtures.json");
    root["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .map(|case| {
            let intent = &case["intent"];
            Case {
                name: case["name"].as_str().expect("name").to_owned(),
                wire: bytes(&case["wire_base64"]),
                intent: PaymentIntent {
                    payer: address(&intent["payer"]),
                    source_token_account: address(&intent["source_token_account"]),
                    destination_token_account: address(&intent["destination_token_account"]),
                    mint: address(&intent["mint"]),
                    amount: amount(&intent["amount"]),
                    decimals: small(&intent["decimals"]),
                },
                policy: PolicySnapshot {
                    mints: case["policy"]["mints"]
                        .as_array()
                        .expect("mints")
                        .iter()
                        .map(|m| MintLimit {
                            mint: address(&m["mint"]),
                            per_payment_limit: amount(&m["per_payment_limit"]),
                        })
                        .collect(),
                    max_priority_fee_lamports: amount(&case["policy"]["max_priority_fee_lamports"]),
                },
                expected: case["expected"].clone(),
            }
        })
        .collect()
}

fn case(name: &str) -> Case {
    cases()
        .into_iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("missing fixture {name}"))
}

#[test]
fn program_ids_match_their_base58_names() {
    for (constant, name) in [
        (
            COMPUTE_BUDGET_PROGRAM,
            "ComputeBudget111111111111111111111111111111",
        ),
        (TOKEN_PROGRAM, "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"),
        (
            TOKEN_2022_PROGRAM,
            "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb",
        ),
        (
            ASSOCIATED_TOKEN_PROGRAM,
            "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL",
        ),
        (SWIG_PROGRAM, "swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB"),
    ] {
        assert_eq!(constant, address(&Value::from(name)), "{name}");
    }
}

#[test]
fn decoder_reproduces_every_field_written_by_kit() {
    let all = cases();
    assert_eq!(all.len(), 26);
    for case in all {
        let decoded = decode_transaction(&case.wire)
            .unwrap_or_else(|e| panic!("{}: decode failed: {e:?}", case.name));
        let expected = &case.expected["message"];
        let message = &decoded.message;

        let signatures: Vec<Vec<u8>> = case.expected["signatures"]
            .as_array()
            .expect("signatures")
            .iter()
            .map(bytes)
            .collect();
        let decoded_signatures: Vec<Vec<u8>> =
            decoded.signatures.iter().map(|s| s.0.to_vec()).collect();
        assert_eq!(decoded_signatures, signatures, "{}: signatures", case.name);

        let version = match &expected["version"] {
            Value::String(s) if s == "legacy" => MessageVersion::Legacy,
            Value::Number(n) if n.as_u64() == Some(0) => MessageVersion::V0,
            other => panic!("{}: unexpected version {other}", case.name),
        };
        assert_eq!(message.version, version, "{}: version", case.name);

        let header = &expected["header"];
        assert_eq!(
            message.header,
            MessageHeader {
                num_required_signatures: small(&header["num_required_signatures"]),
                num_readonly_signed: small(&header["num_readonly_signed"]),
                num_readonly_unsigned: small(&header["num_readonly_unsigned"]),
            },
            "{}: header",
            case.name
        );

        let keys: Vec<Address> = expected["static_accounts"]
            .as_array()
            .expect("static accounts")
            .iter()
            .map(address)
            .collect();
        assert_eq!(message.account_keys, keys, "{}: account keys", case.name);
        assert_eq!(
            Address(message.recent_blockhash),
            address(&expected["recent_blockhash"]),
            "{}: blockhash",
            case.name
        );

        let instructions: Vec<CompiledInstruction> = expected["instructions"]
            .as_array()
            .expect("instructions")
            .iter()
            .map(|ix| CompiledInstruction {
                program_id_index: small(&ix["program_id_index"]),
                accounts: indexes(&ix["accounts"]),
                data: bytes(&ix["data_base64"]),
            })
            .collect();
        assert_eq!(
            message.instructions, instructions,
            "{}: instructions",
            case.name
        );

        let lookups: Vec<AddressTableLookup> = expected["address_table_lookups"]
            .as_array()
            .expect("lookups")
            .iter()
            .map(|l| AddressTableLookup {
                account_key: address(&l["account_key"]),
                writable_indexes: indexes(&l["writable_indexes"]),
                readonly_indexes: indexes(&l["readonly_indexes"]),
            })
            .collect();
        assert_eq!(
            message.address_table_lookups, lookups,
            "{}: lookups",
            case.name
        );
    }
}

fn allowed_checked() -> TokenTransfer {
    TokenTransfer {
        token_program: TOKEN_PROGRAM,
        source: SOURCE,
        mint: MINT,
        destination: DESTINATION,
        authority: PAYER,
        amount: AMOUNT,
        decimals: 6,
    }
}

#[test]
fn verdict_table() {
    let memo = address(&Value::from("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr"));
    let table: Vec<(&str, Verdict)> = vec![
        (
            "allow_legacy_transfer_checked",
            Verdict::Allow(allowed_checked()),
        ),
        (
            "allow_v0_token_2022_transfer_checked",
            Verdict::Allow(TokenTransfer {
                token_program: TOKEN_2022_PROGRAM,
                ..allowed_checked()
            }),
        ),
        (
            "deny_unknown_program",
            Verdict::Deny(DenyReason::UnknownProgram {
                instruction: 1,
                program: memo,
            }),
        ),
        (
            "deny_program_from_lookup_table",
            Verdict::Deny(DenyReason::ProgramFromLookupTable { instruction: 0 }),
        ),
        (
            "deny_account_from_lookup_table",
            Verdict::Deny(DenyReason::AccountFromLookupTable { instruction: 0 }),
        ),
        (
            "deny_amount_mismatch",
            Verdict::Deny(DenyReason::AmountMismatch),
        ),
        (
            "deny_mint_mismatch",
            Verdict::Deny(DenyReason::MintMismatch),
        ),
        (
            "deny_decimals_mismatch",
            Verdict::Deny(DenyReason::DecimalsMismatch),
        ),
        (
            "deny_destination_mismatch",
            Verdict::Deny(DenyReason::DestinationMismatch),
        ),
        (
            "deny_source_mismatch",
            Verdict::Deny(DenyReason::SourceMismatch),
        ),
        (
            "deny_authority_not_payer",
            Verdict::Deny(DenyReason::AuthorityMismatch),
        ),
        (
            "deny_multiple_transfers",
            Verdict::Deny(DenyReason::MultipleTransfers),
        ),
        (
            "deny_plain_transfer",
            Verdict::Deny(DenyReason::UncheckedTransfer { instruction: 0 }),
        ),
        ("deny_no_transfer", Verdict::Deny(DenyReason::NoTransfer)),
        (
            "deny_unsupported_token_instruction",
            Verdict::Deny(DenyReason::UnsupportedTokenInstruction {
                instruction: 0,
                discriminator: Some(4),
            }),
        ),
        (
            "deny_malformed_transfer_data",
            Verdict::Deny(DenyReason::MalformedInstruction { instruction: 0 }),
        ),
        (
            "deny_mint_not_allowed",
            Verdict::Deny(DenyReason::MintNotAllowed),
        ),
        (
            "deny_amount_above_limit",
            Verdict::Deny(DenyReason::AmountAboveLimit),
        ),
        (
            "deny_wrong_fee_payer",
            Verdict::Deny(DenyReason::FeePayerMismatch),
        ),
        (
            "deny_duplicate_compute_unit_price",
            Verdict::Deny(DenyReason::DuplicateComputeBudgetInstruction { instruction: 2 }),
        ),
        (
            "deny_request_heap_frame",
            Verdict::Deny(DenyReason::UnsupportedComputeBudgetInstruction {
                instruction: 0,
                discriminator: Some(1),
            }),
        ),
        (
            "allow_priority_fee_at_cap",
            Verdict::Allow(allowed_checked()),
        ),
        (
            "deny_priority_fee_above_cap",
            Verdict::Deny(DenyReason::PriorityFeeAboveCap),
        ),
        (
            "allow_default_limit_fee_at_cap",
            Verdict::Allow(allowed_checked()),
        ),
        (
            "deny_default_limit_fee_above_cap",
            Verdict::Deny(DenyReason::PriorityFeeAboveCap),
        ),
        (
            "deny_compute_unit_price_overflow",
            Verdict::Deny(DenyReason::PriorityFeeAboveCap),
        ),
    ];
    let all = cases();
    assert_eq!(table.len(), all.len(), "every fixture has a table row");
    for (name, expected) in table {
        let case = all
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("missing fixture {name}"));
        assert_eq!(
            inspect(&case.wire, &case.intent, &case.policy, None),
            expected,
            "{name}"
        );
        assert_eq!(
            inspect(&case.wire, &case.intent, &case.policy, Some(&BINDING)),
            with_swig_binding(expected),
            "{name} with a Swig binding"
        );
    }
}

/// A bound agent's bare transfer that passes the structural checks is denied before the intent
/// and policy checks run.
fn with_swig_binding(expected: Verdict) -> Verdict {
    use DenyReason as R;
    match expected {
        Verdict::Allow(_)
        | Verdict::Deny(
            R::SourceMismatch
            | R::DestinationMismatch
            | R::AuthorityMismatch
            | R::MintMismatch
            | R::DecimalsMismatch
            | R::AmountMismatch
            | R::MintNotAllowed
            | R::AmountAboveLimit,
        ) => Verdict::Deny(R::SwigRequired),
        other => other,
    }
}

#[test]
fn wire_framing_errors_are_undecodable() {
    let allow = case("allow_legacy_transfer_checked");
    let mut trailing = allow.wire.clone();
    trailing.push(0);
    let mut extra_signature = allow.wire.clone();
    extra_signature[0] = 2;
    extra_signature.splice(1..1, [0u8; 64]);
    let mut v1 = case("allow_v0_token_2022_transfer_checked").wire;
    let prefix = 1 + 64;
    assert_eq!(v1[prefix], 0x80);
    v1[prefix] = 0x81;

    let table: Vec<(&str, Vec<u8>, DecodeError)> = vec![
        ("empty", Vec::new(), DecodeError::UnexpectedEnd),
        (
            "truncated",
            allow.wire[..allow.wire.len() - 1].to_vec(),
            DecodeError::UnexpectedEnd,
        ),
        ("trailing byte", trailing, DecodeError::TrailingBytes),
        (
            "signature count above header",
            extra_signature,
            DecodeError::SignatureCountMismatch,
        ),
        ("version 1", v1, DecodeError::UnsupportedVersion(1)),
        (
            "oversized",
            vec![0; wire::MAX_TRANSACTION_SIZE + 1],
            DecodeError::TooLarge,
        ),
    ];
    for (name, bytes, error) in table {
        assert_eq!(
            inspect(&bytes, &allow.intent, &allow.policy, None),
            Verdict::Undecodable(error),
            "{name}"
        );
    }
}

fn assert_safe(wire: &[u8], verdict: &Verdict, intent: &PaymentIntent, context: &str) {
    if let Verdict::Allow(transfer) = verdict {
        let decoded = decode_transaction(wire).expect("allowed wire decodes");
        assert_eq!(decoded.message.account_keys[0], intent.payer, "{context}");
        assert_eq!(transfer.source, intent.source_token_account, "{context}");
        assert_eq!(
            transfer.destination, intent.destination_token_account,
            "{context}"
        );
        assert_eq!(transfer.authority, intent.payer, "{context}");
        assert_eq!(transfer.amount, intent.amount, "{context}");
        assert!(
            transfer.token_program == TOKEN_PROGRAM || transfer.token_program == TOKEN_2022_PROGRAM,
            "{context}"
        );
        assert_eq!(transfer.mint, intent.mint, "{context}");
        assert_eq!(transfer.decimals, intent.decimals, "{context}");
    }
}

#[test]
fn every_single_byte_mutation_and_truncation_is_safe() {
    for name in [
        "allow_legacy_transfer_checked",
        "allow_v0_token_2022_transfer_checked",
    ] {
        let case = case(name);
        for len in 0..case.wire.len() {
            let verdict = inspect(&case.wire[..len], &case.intent, &case.policy, None);
            assert!(
                matches!(verdict, Verdict::Undecodable(_)),
                "{name}: truncated to {len} gave {verdict:?}"
            );
        }
        for position in 0..case.wire.len() {
            for value in 0..=u8::MAX {
                if value == case.wire[position] {
                    continue;
                }
                let mut mutated = case.wire.clone();
                mutated[position] = value;
                let verdict = inspect(&mutated, &case.intent, &case.policy, None);
                assert_safe(
                    &mutated,
                    &verdict,
                    &case.intent,
                    &format!("{name}: byte {position} = {value:#04x}"),
                );
            }
        }
    }
}

struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

#[test]
fn random_bytes_never_panic_or_allow() {
    let allow = case("allow_legacy_transfer_checked");
    let mut rng = XorShift(0x5eed_1234_abcd_0042);
    let mut buffer = Vec::with_capacity(wire::MAX_TRANSACTION_SIZE + 8);
    for iteration in 0..100_000 {
        buffer.clear();
        let len = rng.below(wire::MAX_TRANSACTION_SIZE + 8);
        buffer.extend((0..len).map(|_| rng.next() as u8));
        let verdict = inspect(&buffer, &allow.intent, &allow.policy, None);
        assert!(
            !matches!(verdict, Verdict::Allow(_)),
            "iteration {iteration} allowed random bytes"
        );
    }
}

#[test]
fn random_multi_byte_mutations_are_safe() {
    let allow = case("allow_legacy_transfer_checked");
    let mut rng = XorShift(0x0bad_cafe_f00d_0001);
    for iteration in 0..100_000 {
        let mut mutated = allow.wire.clone();
        for _ in 0..1 + rng.below(4) {
            let position = rng.below(mutated.len());
            mutated[position] = rng.next() as u8;
        }
        let verdict = inspect(&mutated, &allow.intent, &allow.policy, None);
        assert_safe(
            &mutated,
            &verdict,
            &allow.intent,
            &format!("iteration {iteration}"),
        );
    }
}

#[test]
fn priority_fee_rounds_up_and_uses_the_default_limit() {
    let fee = |unit_limit, unit_price_micro_lamports, instructions| {
        ComputeBudget {
            unit_limit,
            unit_price_micro_lamports,
        }
        .priority_fee_lamports(instructions)
    };
    assert_eq!(fee(None, None, 1), Some(0));
    assert_eq!(fee(Some(40_000), Some(1_000), 3), Some(40));
    assert_eq!(fee(Some(40_000), Some(1_001), 3), Some(41));
    assert_eq!(fee(Some(1), Some(1), 3), Some(1));
    assert_eq!(fee(None, Some(1_000), 2), Some(400));
    assert_eq!(fee(None, Some(1_000_000), 64), Some(1_400_000));
    assert_eq!(
        fee(Some(u32::MAX), Some(1_000_000), 1),
        Some(u64::from(u32::MAX))
    );
    assert_eq!(fee(Some(u32::MAX), Some(u64::MAX), 1), None);
}

fn pubkey(address: Address) -> swig::Pubkey {
    swig::Pubkey::from_bytes(address.0)
}

pub(crate) fn swig_wallet(account: Address) -> Address {
    let (wallet, _) = swig::find_swig_wallet_address(&pubkey(account)).expect("wallet address");
    Address(wallet.to_bytes())
}

fn short_vec(wire: &mut Vec<u8>, len: usize) {
    let mut value = u16::try_from(len).expect("short_vec length");
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            wire.push(byte);
            return;
        }
        wire.push(byte | 0x80);
    }
}

fn merge(metas: &mut Vec<AccountMeta>, meta: AccountMeta) {
    match metas.iter_mut().find(|m| m.pubkey == meta.pubkey) {
        Some(existing) => {
            existing.is_signer |= meta.is_signer;
            existing.is_writable |= meta.is_writable;
        }
        None => metas.push(meta),
    }
}

/// An unsigned legacy transaction paid by `payer`. Keys are ordered writable signers (payer
/// first), readonly signers, writable non-signers, then readonly non-signers.
pub(crate) fn legacy_transaction(payer: Address, instructions: &[Instruction]) -> Vec<u8> {
    let mut metas = vec![AccountMeta::writable_signer(pubkey(payer))];
    for instruction in instructions {
        for meta in &instruction.accounts {
            merge(&mut metas, *meta);
        }
        merge(&mut metas, AccountMeta::readonly(instruction.program_id));
    }
    metas.sort_by_key(|m| (!m.is_signer, !m.is_writable));
    let count = |n: usize| u8::try_from(n).expect("u8 count");
    let signers = metas.iter().filter(|m| m.is_signer).count();
    let readonly_signed = metas.iter().filter(|m| m.is_signer && !m.is_writable);
    let readonly_unsigned = metas.iter().filter(|m| !m.is_signer && !m.is_writable);
    let index = |key: swig::Pubkey| count(metas.iter().position(|m| m.pubkey == key).expect("key"));

    let mut wire = Vec::new();
    short_vec(&mut wire, signers);
    for _ in 0..signers {
        wire.extend([0u8; 64]);
    }
    wire.extend([
        count(signers),
        count(readonly_signed.count()),
        count(readonly_unsigned.count()),
    ]);
    short_vec(&mut wire, metas.len());
    for meta in &metas {
        wire.extend(meta.pubkey.to_bytes());
    }
    wire.extend([9u8; 32]);
    short_vec(&mut wire, instructions.len());
    for instruction in instructions {
        wire.push(index(instruction.program_id));
        short_vec(&mut wire, instruction.accounts.len());
        wire.extend(instruction.accounts.iter().map(|m| index(m.pubkey)));
        short_vec(&mut wire, instruction.data.len());
        wire.extend(&instruction.data);
    }
    wire
}

/// An SPL Token `TransferChecked` of six-decimal `MINT`-style tokens.
pub(crate) fn transfer_checked(
    token_program: Address,
    source: Address,
    mint: Address,
    destination: Address,
    authority: Address,
    amount: u64,
) -> Instruction {
    let mut data = vec![12];
    data.extend(amount.to_le_bytes());
    data.push(6);
    Instruction {
        program_id: pubkey(token_program),
        accounts: vec![
            AccountMeta::writable(pubkey(source)),
            AccountMeta::readonly(pubkey(mint)),
            AccountMeta::writable(pubkey(destination)),
            AccountMeta::readonly_signer(pubkey(authority)),
        ],
        data,
    }
}

/// A Swig `SignV2` from the repository's own encoder.
pub(crate) fn sign(
    account: Address,
    wallet: Address,
    authority: Address,
    role_id: u32,
    inner: &[Instruction],
) -> Instruction {
    swig::sign_v2(
        pubkey(account),
        pubkey(wallet),
        pubkey(authority),
        role_id,
        inner,
    )
    .expect("encode SignV2")
}

fn compute_budget(data: Vec<u8>) -> Instruction {
    Instruction {
        program_id: pubkey(COMPUTE_BUDGET_PROGRAM),
        accounts: Vec::new(),
        data,
    }
}

/// `AMOUNT` of `MINT` from the bound Swig wallet's token account to `DESTINATION`.
struct SwigCase {
    wallet: Address,
    source: Address,
    intent: PaymentIntent,
    policy: PolicySnapshot,
}

fn swig_case() -> SwigCase {
    let wallet = swig_wallet(SWIG_ACCOUNT);
    let source = associated_token_account(wallet, TOKEN_PROGRAM, MINT).expect("token account");
    SwigCase {
        wallet,
        source,
        intent: PaymentIntent {
            payer: AGENT,
            source_token_account: source,
            destination_token_account: DESTINATION,
            mint: MINT,
            amount: AMOUNT,
            decimals: 6,
        },
        policy: PolicySnapshot {
            mints: vec![MintLimit {
                mint: MINT,
                per_payment_limit: 5_000_000,
            }],
            max_priority_fee_lamports: 10_000,
        },
    }
}

impl SwigCase {
    fn transfer(&self, amount: u64) -> Instruction {
        transfer_checked(
            TOKEN_PROGRAM,
            self.source,
            MINT,
            DESTINATION,
            self.wallet,
            amount,
        )
    }

    fn signed(&self, inner: &[Instruction]) -> Instruction {
        sign(SWIG_ACCOUNT, self.wallet, AGENT, 1, inner)
    }

    fn wire(&self, instructions: &[Instruction]) -> Vec<u8> {
        legacy_transaction(AGENT, instructions)
    }

    fn inspect(&self, wire: &[u8], intent: &PaymentIntent) -> Verdict {
        inspect(wire, intent, &self.policy, Some(&BINDING))
    }

    fn allowed(&self) -> Verdict {
        Verdict::Allow(TokenTransfer {
            token_program: TOKEN_PROGRAM,
            source: self.source,
            mint: MINT,
            destination: DESTINATION,
            authority: self.wallet,
            amount: AMOUNT,
            decimals: 6,
        })
    }
}

#[test]
fn an_exact_swig_wrapped_transfer_within_policy_is_allowed() {
    let c = swig_case();
    let wire = c.wire(&[c.signed(&[c.transfer(AMOUNT)])]);
    assert_eq!(c.inspect(&wire, &c.intent), c.allowed());

    let mut limit = vec![2];
    limit.extend(40_000u32.to_le_bytes());
    let mut price = vec![3];
    price.extend(1_000u64.to_le_bytes());
    let budgeted = c.wire(&[
        compute_budget(limit),
        compute_budget(price),
        c.signed(&[c.transfer(AMOUNT)]),
    ]);
    assert_eq!(c.inspect(&budgeted, &c.intent), c.allowed());
}

#[test]
fn a_swig_wrapped_token_2022_transfer_is_allowed() {
    let c = swig_case();
    let source = associated_token_account(c.wallet, TOKEN_2022_PROGRAM, MINT).expect("ata");
    assert_ne!(source, c.source);
    let inner = transfer_checked(
        TOKEN_2022_PROGRAM,
        source,
        MINT,
        DESTINATION,
        c.wallet,
        AMOUNT,
    );
    let intent = PaymentIntent {
        source_token_account: source,
        ..c.intent.clone()
    };
    assert_eq!(
        c.inspect(&c.wire(&[c.signed(&[inner])]), &intent),
        Verdict::Allow(TokenTransfer {
            token_program: TOKEN_2022_PROGRAM,
            source,
            mint: MINT,
            destination: DESTINATION,
            authority: c.wallet,
            amount: AMOUNT,
            decimals: 6,
        })
    );
}

#[test]
fn swig_wrapped_payments_outside_the_binding_or_intent_are_denied() {
    let c = swig_case();
    let memo = address(&Value::from("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr"));
    let transfer = c.transfer(AMOUNT);
    let from = |source, authority| {
        transfer_checked(TOKEN_PROGRAM, source, MINT, DESTINATION, authority, AMOUNT)
    };
    let other_wallet = swig_wallet(OTHER);
    let other_source = associated_token_account(other_wallet, TOKEN_PROGRAM, MINT).expect("ata");
    let payer = |payer| PaymentIntent {
        payer,
        ..c.intent.clone()
    };
    let source = |source| PaymentIntent {
        source_token_account: source,
        ..c.intent.clone()
    };
    let mut unsigned = c.signed(std::slice::from_ref(&transfer));
    unsigned.accounts[2].is_signer = false;
    let mut unchecked = transfer.clone();
    unchecked.data[0] = 3;
    let memo_instruction = Instruction {
        program_id: pubkey(memo),
        accounts: Vec::new(),
        data: b"tsix".to_vec(),
    };
    let remove =
        swig::remove_authority_v1(pubkey(SWIG_ACCOUNT), pubkey(AGENT), pubkey(AGENT), 1, 1);

    let table: Vec<(&str, Vec<u8>, PaymentIntent, DenyReason)> = vec![
        (
            "wrong role id",
            c.wire(&[sign(
                SWIG_ACCOUNT,
                c.wallet,
                AGENT,
                2,
                std::slice::from_ref(&transfer),
            )]),
            c.intent.clone(),
            DenyReason::SwigRoleMismatch,
        ),
        (
            "another Swig account with its own wallet",
            c.wire(&[sign(
                OTHER,
                other_wallet,
                AGENT,
                1,
                &[from(other_source, other_wallet)],
            )]),
            source(other_source),
            DenyReason::SwigAccountMismatch,
        ),
        (
            "a wallet not derived from the bound account",
            c.wire(&[sign(
                SWIG_ACCOUNT,
                other_wallet,
                AGENT,
                1,
                std::slice::from_ref(&transfer),
            )]),
            c.intent.clone(),
            DenyReason::SwigWalletMismatch,
        ),
        (
            "another agent authority",
            legacy_transaction(
                OTHER,
                &[sign(
                    SWIG_ACCOUNT,
                    c.wallet,
                    OTHER,
                    1,
                    std::slice::from_ref(&transfer),
                )],
            ),
            payer(OTHER),
            DenyReason::SwigAuthorityMismatch,
        ),
        (
            "bound authority does not sign",
            legacy_transaction(OTHER, &[unsigned]),
            payer(OTHER),
            DenyReason::SwigAuthorityMismatch,
        ),
        (
            "declared payer is not the agent authority",
            legacy_transaction(OTHER, &[c.signed(std::slice::from_ref(&transfer))]),
            payer(OTHER),
            DenyReason::PayerNotAgentAuthority,
        ),
        (
            "declared source is not the Swig token account",
            c.wire(&[c.signed(std::slice::from_ref(&transfer))]),
            source(SOURCE),
            DenyReason::IntentSourceNotSwigTokenAccount,
        ),
        (
            "inner transfer from a non-Swig source",
            c.wire(&[c.signed(&[from(other_source, c.wallet)])]),
            source(other_source),
            DenyReason::SwigSourceMismatch,
        ),
        (
            "inner transfer not authorized by the Swig wallet",
            c.wire(&[c.signed(&[from(c.source, AGENT)])]),
            c.intent.clone(),
            DenyReason::SwigTransferAuthorityMismatch,
        ),
        (
            "two inner instructions",
            c.wire(&[c.signed(&[transfer.clone(), transfer.clone()])]),
            c.intent.clone(),
            DenyReason::SwigInnerInstructionCount { instruction: 0 },
        ),
        (
            "no inner instruction",
            c.wire(&[c.signed(&[])]),
            c.intent.clone(),
            DenyReason::SwigInnerInstructionCount { instruction: 0 },
        ),
        (
            "unknown inner program",
            c.wire(&[c.signed(&[memo_instruction])]),
            c.intent.clone(),
            DenyReason::UnknownInnerProgram {
                instruction: 0,
                program: memo,
            },
        ),
        (
            "unchecked inner transfer",
            c.wire(&[c.signed(&[unchecked])]),
            c.intent.clone(),
            DenyReason::UncheckedTransfer { instruction: 0 },
        ),
        (
            "amount above the per-payment limit",
            c.wire(&[c.signed(&[c.transfer(5_000_001)])]),
            PaymentIntent {
                amount: 5_000_001,
                ..c.intent.clone()
            },
            DenyReason::AmountAboveLimit,
        ),
        (
            "amount differs from the declared payment",
            c.wire(&[c.signed(std::slice::from_ref(&transfer))]),
            PaymentIntent {
                amount: AMOUNT + 1,
                ..c.intent.clone()
            },
            DenyReason::AmountMismatch,
        ),
        (
            "destination differs from the declared payment",
            c.wire(&[c.signed(std::slice::from_ref(&transfer))]),
            PaymentIntent {
                destination_token_account: OTHER,
                ..c.intent.clone()
            },
            DenyReason::DestinationMismatch,
        ),
        (
            "a Swig instruction other than SignV2",
            c.wire(&[remove]),
            c.intent.clone(),
            DenyReason::UnsupportedSwigInstruction {
                instruction: 0,
                discriminator: Some(2),
            },
        ),
        (
            "a direct transfer beside the SignV2",
            c.wire(&[
                c.signed(std::slice::from_ref(&transfer)),
                from(SOURCE, AGENT),
            ]),
            c.intent.clone(),
            DenyReason::MultipleTransfers,
        ),
    ];
    for (name, wire, intent, reason) in table {
        assert_eq!(c.inspect(&wire, &intent), Verdict::Deny(reason), "{name}");
    }
}

#[test]
fn a_bare_transfer_by_a_swig_bound_agent_is_denied() {
    let c = swig_case();
    let bare = transfer_checked(TOKEN_PROGRAM, c.source, MINT, DESTINATION, AGENT, AMOUNT);
    let wire = c.wire(&[bare]);
    let intent = PaymentIntent {
        payer: AGENT,
        ..c.intent.clone()
    };
    assert_eq!(
        inspect(&wire, &intent, &c.policy, None),
        Verdict::Allow(TokenTransfer {
            authority: AGENT,
            ..match c.allowed() {
                Verdict::Allow(transfer) => transfer,
                other => panic!("{other:?}"),
            }
        })
    );
    assert_eq!(
        c.inspect(&wire, &intent),
        Verdict::Deny(DenyReason::SwigRequired)
    );
}

#[test]
fn without_a_binding_swig_is_an_unknown_program() {
    let c = swig_case();
    let wire = c.wire(&[c.signed(&[c.transfer(AMOUNT)])]);
    assert_eq!(
        inspect(&wire, &c.intent, &c.policy, None),
        Verdict::Deny(DenyReason::UnknownProgram {
            instruction: 0,
            program: SWIG_PROGRAM,
        })
    );
}

#[test]
fn every_single_byte_mutation_of_a_swig_payment_is_safe() {
    let c = swig_case();
    let wire = c.wire(&[c.signed(&[c.transfer(AMOUNT)])]);
    let allowed = c.allowed();
    assert_eq!(c.inspect(&wire, &c.intent), allowed);
    for len in 0..wire.len() {
        let verdict = c.inspect(&wire[..len], &c.intent);
        assert!(
            matches!(verdict, Verdict::Undecodable(_)),
            "truncated to {len} gave {verdict:?}"
        );
    }
    for position in 0..wire.len() {
        for value in 0..=u8::MAX {
            if value == wire[position] {
                continue;
            }
            let mut mutated = wire.clone();
            mutated[position] = value;
            let verdict = c.inspect(&mutated, &c.intent);
            if matches!(verdict, Verdict::Allow(_)) {
                assert_eq!(verdict, allowed, "byte {position} = {value:#04x}");
            }
        }
    }
}
