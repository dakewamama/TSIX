use super::*;
use crate::swig::{Actions, Pubkey};

pub(crate) const WRAPPED_SOL: &str = "So11111111111111111111111111111111111111112";
pub(crate) const DEVNET_USDC: &str = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU";
const TOKEN_PROGRAM: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

/// Role 1 of `agent_account()` and its Ed25519 authority.
pub(crate) const AGENT: RoleBinding = RoleBinding {
    role_id: 1,
    authority: Address([0x11; 32]),
};

fn key(text: &str) -> Pubkey {
    Pubkey::from_base58(text).unwrap()
}

fn address(text: &str) -> Address {
    Address(key(text).to_bytes())
}

/// A role: authority type, authority bytes, id and actions.
type RoleSpec<'a> = (u16, &'a [u8], u32, Actions);

/// Builds account data with the header and position layout, using the Swig action encoder.
pub(crate) fn swig_account(role_counter: u32, roles: &[RoleSpec<'_>]) -> Vec<u8> {
    let mut data = vec![DISCRIMINATOR_CONFIG, 254];
    data.extend_from_slice(&[9; 32]);
    data.extend_from_slice(&(roles.len() as u16).to_le_bytes());
    data.extend_from_slice(&role_counter.to_le_bytes());
    data.extend_from_slice(&[255, 0, 0, 0, 0, 0, 0, 0]);
    for (authority_type, authority, id, actions) in roles {
        let encoded = actions.encode().unwrap();
        let offset = data.len() - HEADER_LEN;
        let boundary = offset + POSITION_LEN + authority.len() + encoded.len();
        data.extend_from_slice(&authority_type.to_le_bytes());
        data.extend_from_slice(&(authority.len() as u16).to_le_bytes());
        data.extend_from_slice(&u16::from(actions.count().unwrap()).to_le_bytes());
        data.extend_from_slice(&[0, 0]);
        data.extend_from_slice(&id.to_le_bytes());
        data.extend_from_slice(&(boundary as u32).to_le_bytes());
        data.extend_from_slice(authority);
        data.extend_from_slice(&encoded);
    }
    data
}

/// Role 1 held by `authority` with `actions`.
pub(crate) fn role_account(authority: [u8; 32], actions: Actions) -> Vec<u8> {
    swig_account(2, &[(AUTHORITY_ED25519, &authority, 1, actions)])
}

/// Owner role 0 with `All`; agent role 1 with a fixed and a recurring limit plus a program grant.
pub(crate) fn agent_account() -> Vec<u8> {
    swig_account(
        2,
        &[
            (AUTHORITY_ED25519, &[0x22; 32], 0, Actions::new().all()),
            (
                AUTHORITY_ED25519,
                &[0x11; 32],
                1,
                Actions::new()
                    .token_limit(key(DEVNET_USDC), 5_000_000)
                    .token_recurring_limit(key(WRAPPED_SOL), 216_000, 1_000_000_000)
                    .program(key(TOKEN_PROGRAM)),
            ),
        ],
    )
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn fixture_matches_the_swig_account_layout_byte_for_byte() {
    let expected = hex(concat!(
        // header: discriminator, bump, id, roles 2, role_counter 2, wallet bump, padding, counter
        "01fe",
        "0909090909090909090909090909090909090909090909090909090909090909",
        "0200",
        "02000000",
        "ff000000",
        "00000000",
        // role 0: Ed25519, 32 bytes, 1 action, id 0, boundary 56
        "0100",
        "2000",
        "0100",
        "0000",
        "00000000",
        "38000000",
        "2222222222222222222222222222222222222222222222222222222222222222",
        "0700000008000000",
        // role 1: Ed25519, 32 bytes, 3 actions, id 1, boundary 56 + 16 + 32 + 48 + 72 + 40 = 264
        "0100",
        "2000",
        "0300",
        "0000",
        "01000000",
        "08010000",
        "1111111111111111111111111111111111111111111111111111111111111111",
        // TokenLimit(devnet USDC, 5_000_000)
        "0500280030000000",
        "3b442cb3912157f13a933d0134282d032b5ffecd01a2dbf1b7790608df002ea7",
        "404b4c0000000000",
        // TokenRecurringLimit(wrapped SOL, window 216_000, limit = current = 1e9, last reset 0)
        "0600400078000000",
        "069b8857feab8184fb687f634618c035dac439dc1aeb3b5598a0f00000000001",
        "c04b030000000000",
        "00ca9a3b00000000",
        "00ca9a3b00000000",
        "0000000000000000",
        // Program(token program)
        "03002000a0000000",
        "06ddf6e1d765a193d9cbe146ceeb79ac1cb485ed5f5b37913a8cf5857eff00a9",
    ));
    assert_eq!(agent_account(), expected);
}

#[test]
fn agent_role_limits_decode_into_mint_budgets() {
    let state = decode_role(&agent_account(), AGENT, Slot(412_000_017)).unwrap();
    assert_eq!(
        state,
        PolicyState::Active(PolicyRecord {
            mints: vec![
                MintBudget {
                    mint: address(DEVNET_USDC),
                    per_payment_limit: 5_000_000,
                    available: 5_000_000,
                    committed: 0,
                    settled: 0,
                    window_slots: None,
                },
                MintBudget {
                    mint: address(WRAPPED_SOL),
                    per_payment_limit: 1_000_000_000,
                    available: 1_000_000_000,
                    committed: 0,
                    settled: 0,
                    window_slots: Some(216_000),
                },
            ],
            max_priority_fee_lamports: 0,
        })
    );
}

/// Offset of the recurring limit's `current` in `agent_account()`: header, role 0 (56 bytes),
/// role 1 position and authority (48), the TokenLimit action (48), the action header (8), then
/// mint, window and limit (48).
pub(crate) const RECURRING_CURRENT: usize = HEADER_LEN + 56 + 48 + 48 + 8 + 48;
pub(crate) const RECURRING_LAST_RESET: usize = RECURRING_CURRENT + 8;

#[test]
fn a_recurring_limit_reports_the_spent_window_until_its_refill_is_due() {
    let mut data = agent_account();
    data[RECURRING_CURRENT..RECURRING_CURRENT + 8].copy_from_slice(&250_000_000u64.to_le_bytes());
    data[RECURRING_LAST_RESET..RECURRING_LAST_RESET + 8]
        .copy_from_slice(&411_984_000u64.to_le_bytes());
    let recurring = |slot| match decode_role(&data, AGENT, Slot(slot)).unwrap() {
        PolicyState::Active(record) => (record.mints[1].available, record.mints[1].settled),
        other => panic!("{other:?}"),
    };
    assert_eq!(recurring(412_200_000), (250_000_000, 750_000_000));
    assert_eq!(recurring(412_200_001), (1_000_000_000, 0));
}

#[test]
fn a_removed_role_is_revoked_and_a_closed_account_is_closed() {
    let data = swig_account(
        2,
        &[(AUTHORITY_ED25519, &[0x22; 32], 0, Actions::new().all())],
    );
    assert_eq!(decode_role(&data, AGENT, Slot(9)), Ok(PolicyState::Revoked));
    let mut closed = agent_account();
    closed[0] = DISCRIMINATOR_CLOSED;
    assert_eq!(
        decode_role(&closed, AGENT, Slot(9)),
        Ok(PolicyState::Closed)
    );
}

fn agent(actions: Actions) -> Vec<u8> {
    swig_account(2, &[(AUTHORITY_ED25519, &[0x11; 32], 1, actions)])
}

fn decode(data: &[u8]) -> Result<PolicyState, SwigDecodeError> {
    decode_role(data, AGENT, Slot(9))
}

#[test]
fn malformed_headers_and_roles_fail_closed() {
    assert_eq!(
        decode(&agent_account()[..47]),
        Err(SwigDecodeError::TruncatedHeader)
    );
    let mut unknown = agent_account();
    unknown[0] = 2;
    assert_eq!(
        decode(&unknown),
        Err(SwigDecodeError::UnknownDiscriminator(2))
    );
    assert_eq!(
        decode_role(
            &agent_account(),
            RoleBinding {
                role_id: 2,
                ..AGENT
            },
            Slot(9)
        ),
        Err(SwigDecodeError::UnknownRole(2))
    );
    assert_eq!(
        decode(&agent_account()[..HEADER_LEN + 60]),
        Err(SwigDecodeError::TruncatedRole { offset: 56 })
    );
    assert_eq!(
        decode(&agent_account()[..HEADER_LEN + 200]),
        Err(SwigDecodeError::BadRoleBoundary { offset: 56 })
    );
    let usdc = key(DEVNET_USDC);
    let twice = swig_account(
        2,
        &[
            (AUTHORITY_ED25519, &[0x22; 32], 1, Actions::new()),
            (
                AUTHORITY_ED25519,
                &[0x11; 32],
                1,
                Actions::new().token_limit(usdc, 1),
            ),
        ],
    );
    assert_eq!(decode(&twice), Err(SwigDecodeError::DuplicateRoleId(1)));
    let beyond = swig_account(
        2,
        &[
            (AUTHORITY_ED25519, &[0x22; 32], 5, Actions::new()),
            (
                AUTHORITY_ED25519,
                &[0x11; 32],
                1,
                Actions::new().token_limit(usdc, 1),
            ),
        ],
    );
    assert_eq!(
        decode(&beyond),
        Err(SwigDecodeError::RoleIdBeyondCounter(5))
    );
}

#[test]
fn unbounded_or_ambiguous_limits_fail_closed() {
    let usdc = key(DEVNET_USDC);
    let usdc_address = address(DEVNET_USDC);
    assert_eq!(
        decode(&agent(Actions::new().token_limit(usdc, 1).all())),
        Err(SwigDecodeError::UnboundedRole(7))
    );
    assert_eq!(
        decode(&agent(
            Actions::new()
                .token_limit(usdc, 1)
                .token_recurring_limit(usdc, 10, 1)
        )),
        Err(SwigDecodeError::DuplicateMintLimit(usdc_address))
    );
    assert_eq!(
        decode(&agent(Actions::new().token_recurring_limit(usdc, 0, 1))),
        Err(SwigDecodeError::ZeroWindow(usdc_address))
    );
    let mut overfull = agent(Actions::new().token_recurring_limit(usdc, 10, 5));
    let current = HEADER_LEN + 48 + 8 + 48;
    overfull[current..current + 8].copy_from_slice(&6u64.to_le_bytes());
    assert_eq!(
        decode(&overfull),
        Err(SwigDecodeError::CurrentExceedsLimit(usdc_address))
    );
}

#[test]
fn malformed_actions_and_authorities_fail_closed() {
    let limit = agent(Actions::new().token_limit(key(DEVNET_USDC), 1));
    let action = HEADER_LEN + 48;
    let patched = |offset: usize, bytes: &[u8]| {
        let mut data = limit.clone();
        data[offset..offset + bytes.len()].copy_from_slice(bytes);
        decode(&data)
    };
    assert_eq!(
        patched(action, &28u16.to_le_bytes()),
        Err(SwigDecodeError::UnknownPermission(28))
    );
    assert_eq!(
        patched(action + 2, &[32, 0, 40, 0, 0, 0]),
        Err(SwigDecodeError::ActionLength {
            permission: 5,
            length: 32
        })
    );
    assert_eq!(
        patched(action + 4, &47u32.to_le_bytes()),
        Err(SwigDecodeError::BadActionBoundary { offset: 0 })
    );
    assert_eq!(
        patched(action + 2, &48u16.to_le_bytes()),
        Err(SwigDecodeError::TruncatedAction { offset: 0 })
    );
    assert_eq!(
        patched(HEADER_LEN + 4, &2u16.to_le_bytes()),
        Err(SwigDecodeError::ActionCount {
            declared: 2,
            found: 1
        })
    );
    assert_eq!(
        patched(HEADER_LEN, &3u16.to_le_bytes()),
        Err(SwigDecodeError::UnsupportedAuthority(3))
    );
    assert_eq!(
        patched(HEADER_LEN, &2u16.to_le_bytes()),
        Err(SwigDecodeError::AuthorityLength {
            authority_type: 2,
            length: 32
        })
    );
}

#[test]
fn a_role_held_by_another_authority_fails_closed() {
    let other = RoleBinding {
        authority: Address([0x22; 32]),
        ..AGENT
    };
    assert_eq!(
        decode_role(&agent_account(), other, Slot(9)),
        Err(SwigDecodeError::AuthorityMismatch)
    );
    let session = swig_account(
        2,
        &[(
            AUTHORITY_ED25519_SESSION,
            &[[0x11; 32], [0x77; 32], [0; 32]].concat()[..80],
            1,
            Actions::new().token_limit(key(DEVNET_USDC), 1),
        )],
    );
    assert!(matches!(decode(&session), Ok(PolicyState::Active(_))));
    assert_eq!(
        decode_role(&session, other, Slot(9)),
        Err(SwigDecodeError::AuthorityMismatch)
    );
}

/// Rent claimer, active sub-account count 2 and a `tsix` config seed prefix.
const BENIGN_TAIL: &str = concat!(
    "01012000",
    "00000000",
    "3333333333333333333333333333333333333333333333333333333333333333",
    "02010800",
    "00000000",
    "0200000000000000",
    "04010400",
    "00000000",
    "74736978",
);

/// An authorization lock entry with next lock id 8 and one lock: 1_000_000 base units of a token
/// account, reserved by role 0 until slot 1_000, lock id 7.
const LOCK_TAIL: &str = concat!(
    "03015800",
    "08000000",
    "4444444444444444444444444444444444444444444444444444444444444444",
    "3b442cb3912157f13a933d0134282d032b5ffecd01a2dbf1b7790608df002ea7",
    "40420f0000000000",
    "e803000000000000",
    "00000000",
    "07000000",
);

/// Offset of the lock's amount within `LOCK_TAIL`: entry header, asset account and mint.
const LOCK_AMOUNT: usize = 8 + 64;

fn with_tail(tail: &[u8]) -> Vec<u8> {
    let mut data = agent_account();
    data.extend_from_slice(tail);
    data
}

fn decode_at(tail: &[u8], slot: u64) -> Result<PolicyState, SwigDecodeError> {
    decode_role(&with_tail(tail), AGENT, Slot(slot))
}

#[test]
fn benign_tail_entries_leave_the_budget_unchanged() {
    let plain = decode_role(&agent_account(), AGENT, Slot(999)).unwrap();
    assert_eq!(decode_at(&hex(BENIGN_TAIL), 999), Ok(plain));
}

#[test]
fn an_authorization_lock_fails_closed_until_it_expires_or_is_captured() {
    let tail = hex(LOCK_TAIL);
    assert_eq!(
        decode_at(&tail, 999),
        Err(SwigDecodeError::ActiveAuthorizationLock { lock_id: 7 })
    );
    let mut benign_then_lock = hex(BENIGN_TAIL);
    benign_then_lock.extend_from_slice(&tail);
    assert_eq!(
        decode_at(&benign_then_lock, 0),
        Err(SwigDecodeError::ActiveAuthorizationLock { lock_id: 7 })
    );
    let plain = decode_role(&agent_account(), AGENT, Slot(1_000)).unwrap();
    assert_eq!(decode_at(&tail, 1_000), Ok(plain));
    let mut captured = tail.clone();
    captured[LOCK_AMOUNT..LOCK_AMOUNT + 8].fill(0);
    assert!(matches!(
        decode_at(&captured, 999),
        Ok(PolicyState::Active(_))
    ));
}

#[test]
fn unknown_duplicate_or_malformed_tail_entries_fail_closed() {
    let tail_offset = agent_account().len();
    let mut unknown = hex(BENIGN_TAIL);
    unknown[0] = 5;
    assert_eq!(
        decode_at(&unknown, 9),
        Err(SwigDecodeError::UnknownTailKind(5))
    );
    let mut zero = hex(BENIGN_TAIL);
    zero[0] = 0;
    assert_eq!(
        decode_at(&zero, 9),
        Err(SwigDecodeError::UnknownTailKind(0))
    );
    let twice = [hex(BENIGN_TAIL), hex(BENIGN_TAIL)].concat();
    assert_eq!(
        decode_at(&twice, 9),
        Err(SwigDecodeError::DuplicateTailKind(1))
    );
    assert_eq!(
        decode_at(&hex(BENIGN_TAIL)[..5], 9),
        Err(SwigDecodeError::TruncatedTail {
            offset: tail_offset
        })
    );
    assert_eq!(
        decode_at(&hex(LOCK_TAIL)[..90], 1_000),
        Err(SwigDecodeError::TruncatedTail {
            offset: tail_offset
        })
    );
    let patched = |text: &str, offset: usize, bytes: &[u8]| {
        let mut tail = hex(text);
        tail[offset..offset + bytes.len()].copy_from_slice(bytes);
        decode_at(&tail, 1_000)
    };
    for (text, offset, bytes, kind) in [
        (BENIGN_TAIL, 1, &[2u8][..], 1),
        (BENIGN_TAIL, 4, &[1], 1),
        (BENIGN_TAIL, 2, &[31], 1),
        (BENIGN_TAIL, 48 + 4, &[1], 2),
        (LOCK_TAIL, 4, &[7], 3),
        (LOCK_TAIL, 8 + 84, &[8], 3),
        (LOCK_TAIL, 2, &[87], 3),
    ] {
        assert_eq!(
            patched(text, offset, bytes),
            Err(SwigDecodeError::BadTailEntry(kind)),
            "{offset}"
        );
    }
}
