use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;

use super::{wire::*, *};

const FIXTURES: &str = include_str!("../../tests/fixtures/inspection/fixtures.json");

const PAYER: Address = Address([1; 32]);
const SOURCE: Address = Address([2; 32]);
const DESTINATION: Address = Address([3; 32]);
const MINT: Address = Address([4; 32]);
const AMOUNT: u64 = 2_500_000;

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
            inspect(&case.wire, &case.intent, &case.policy),
            expected,
            "{name}"
        );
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
            inspect(&bytes, &allow.intent, &allow.policy),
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
            let verdict = inspect(&case.wire[..len], &case.intent, &case.policy);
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
                let verdict = inspect(&mutated, &case.intent, &case.policy);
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
        let verdict = inspect(&buffer, &allow.intent, &allow.policy);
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
        let verdict = inspect(&mutated, &allow.intent, &allow.policy);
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
