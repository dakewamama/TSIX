//! Decodes one role of a Swig account into the mirror's policy state.
//!
//! The layout matches the deployed Swig program `3.0.0` (`swig-wallet` state crate at
//! `c6412783`): a 48-byte header, then roles. Each role is a 16-byte position, its authority and
//! its actions. Role boundaries are offsets into the roles region; action boundaries are offsets
//! into the role's actions. Anything this decoder cannot account for is an error, never a guess.

#[cfg(test)]
pub(crate) mod tests;

use std::{collections::HashSet, fmt};

use super::{MintBudget, PolicyRecord, PolicyState, Slot};
use crate::inspection::Address;

const HEADER_LEN: usize = 48;
const POSITION_LEN: usize = 16;
const ACTION_HEADER_LEN: usize = 8;

const DISCRIMINATOR_CONFIG: u8 = 1;
const DISCRIMINATOR_CLOSED: u8 = 255;

const AUTHORITY_ED25519: u16 = 1;
const AUTHORITY_ED25519_SESSION: u16 = 2;

const PERMISSION_TOKEN_LIMIT: u16 = 5;
const PERMISSION_TOKEN_RECURRING_LIMIT: u16 = 6;
const PERMISSION_ALL: u16 = 7;
const PERMISSION_MANAGE_AUTHORITY: u16 = 8;
const PERMISSION_ALL_BUT_MANAGE_AUTHORITY: u16 = 15;

/// Why a Swig account could not be decoded into a policy. Every variant fails closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwigDecodeError {
    /// The account is shorter than the 48-byte header.
    TruncatedHeader,
    /// The discriminator is neither a Swig config account nor a closed account.
    UnknownDiscriminator(u8),
    /// A role position or its authority runs past the account data.
    TruncatedRole { offset: usize },
    /// A role boundary does not cover its position and authority, or runs past the data.
    BadRoleBoundary { offset: usize },
    /// Two roles carry the same id.
    DuplicateRoleId(u32),
    /// A role id is not below the account's role counter.
    RoleIdBeyondCounter(u32),
    /// The requested role id was never issued by this account.
    UnknownRole(u32),
    /// The agent role's authority type is not one this decoder reads.
    UnsupportedAuthority(u16),
    /// The authority length does not match its type.
    AuthorityLength { authority_type: u16, length: u16 },
    /// An action header or payload runs past the role.
    TruncatedAction { offset: usize },
    /// An action boundary does not equal the end of its payload.
    BadActionBoundary { offset: usize },
    /// The role's action count does not match its action bytes.
    ActionCount { declared: u16, found: usize },
    /// A permission number outside the program's enum.
    UnknownPermission(u16),
    /// A limit action has the wrong payload length.
    ActionLength { permission: u16, length: u16 },
    /// The role can spend or widen limits without a per-mint cap.
    UnboundedRole(u16),
    /// More than one limit action names the same mint.
    DuplicateMintLimit(Address),
    /// A recurring limit with a zero window, which the program refuses to run.
    ZeroWindow(Address),
    /// A recurring limit whose current amount exceeds its limit.
    CurrentExceedsLimit(Address),
}

impl fmt::Display for SwigDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TruncatedHeader => f.write_str("swig account is shorter than its header"),
            Self::UnknownDiscriminator(value) => write!(f, "unknown swig discriminator {value}"),
            Self::TruncatedRole { offset } => write!(f, "swig role at {offset} is truncated"),
            Self::BadRoleBoundary { offset } => {
                write!(f, "swig role at {offset} has an invalid boundary")
            }
            Self::DuplicateRoleId(id) => write!(f, "swig role id {id} appears twice"),
            Self::RoleIdBeyondCounter(id) => {
                write!(f, "swig role id {id} is not below the role counter")
            }
            Self::UnknownRole(id) => write!(f, "swig role id {id} was never issued"),
            Self::UnsupportedAuthority(kind) => {
                write!(f, "swig authority type {kind} is not supported")
            }
            Self::AuthorityLength {
                authority_type,
                length,
            } => write!(
                f,
                "swig authority type {authority_type} has length {length}"
            ),
            Self::TruncatedAction { offset } => write!(f, "swig action at {offset} is truncated"),
            Self::BadActionBoundary { offset } => {
                write!(f, "swig action at {offset} has an invalid boundary")
            }
            Self::ActionCount { declared, found } => {
                write!(f, "swig role declares {declared} actions but holds {found}")
            }
            Self::UnknownPermission(value) => write!(f, "unknown swig permission {value}"),
            Self::ActionLength { permission, length } => {
                write!(f, "swig permission {permission} has length {length}")
            }
            Self::UnboundedRole(permission) => {
                write!(f, "swig permission {permission} leaves the role unbounded")
            }
            Self::DuplicateMintLimit(_) => f.write_str("two swig limits name the same mint"),
            Self::ZeroWindow(_) => f.write_str("swig recurring limit has a zero window"),
            Self::CurrentExceedsLimit(_) => {
                f.write_str("swig recurring limit holds more than its limit")
            }
        }
    }
}

impl std::error::Error for SwigDecodeError {}

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        data.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn u64_at(data: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        data.get(offset..offset + 8)?.try_into().ok()?,
    ))
}

fn address_at(data: &[u8], offset: usize) -> Option<Address> {
    Some(Address(data.get(offset..offset + 32)?.try_into().ok()?))
}

struct Role<'a> {
    authority_type: u16,
    authority_length: u16,
    num_actions: u16,
    actions: &'a [u8],
}

/// Decodes `role_id` of a Swig account at `slot`. A closed account is `Closed`; a role the
/// account issued but no longer holds is `Revoked`.
pub fn decode_role(data: &[u8], role_id: u32, slot: Slot) -> Result<PolicyState, SwigDecodeError> {
    let header = data
        .get(..HEADER_LEN)
        .ok_or(SwigDecodeError::TruncatedHeader)?;
    match header[0] {
        DISCRIMINATOR_CONFIG => {}
        DISCRIMINATOR_CLOSED => return Ok(PolicyState::Closed),
        other => return Err(SwigDecodeError::UnknownDiscriminator(other)),
    }
    let role_count = u16_at(header, 34).ok_or(SwigDecodeError::TruncatedHeader)?;
    let role_counter = u32_at(header, 36).ok_or(SwigDecodeError::TruncatedHeader)?;
    if role_id >= role_counter {
        return Err(SwigDecodeError::UnknownRole(role_id));
    }
    let roles = &data[HEADER_LEN..];
    let mut cursor = 0usize;
    let mut ids = HashSet::with_capacity(usize::from(role_count));
    let mut found = None;
    for _ in 0..role_count {
        let truncated = SwigDecodeError::TruncatedRole { offset: cursor };
        let position = roles.get(cursor..cursor + POSITION_LEN).ok_or(truncated)?;
        let authority_type = u16_at(position, 0).ok_or(truncated)?;
        let authority_length = u16_at(position, 2).ok_or(truncated)?;
        let num_actions = u16_at(position, 4).ok_or(truncated)?;
        let id = u32_at(position, 8).ok_or(truncated)?;
        let boundary = u32_at(position, 12).ok_or(truncated)? as usize;
        let actions_start = cursor + POSITION_LEN + usize::from(authority_length);
        if boundary < actions_start || boundary > roles.len() {
            return Err(SwigDecodeError::BadRoleBoundary { offset: cursor });
        }
        if !ids.insert(id) {
            return Err(SwigDecodeError::DuplicateRoleId(id));
        }
        if id >= role_counter {
            return Err(SwigDecodeError::RoleIdBeyondCounter(id));
        }
        if id == role_id {
            found = Some(Role {
                authority_type,
                authority_length,
                num_actions,
                actions: &roles[actions_start..boundary],
            });
        }
        cursor = boundary;
    }
    match found {
        Some(role) => decode_actions(role, slot).map(PolicyState::Active),
        None => Ok(PolicyState::Revoked),
    }
}

fn decode_actions(role: Role<'_>, slot: Slot) -> Result<PolicyRecord, SwigDecodeError> {
    let expected_length = match role.authority_type {
        AUTHORITY_ED25519 => 32,
        AUTHORITY_ED25519_SESSION => 80,
        other => return Err(SwigDecodeError::UnsupportedAuthority(other)),
    };
    if role.authority_length != expected_length {
        return Err(SwigDecodeError::AuthorityLength {
            authority_type: role.authority_type,
            length: role.authority_length,
        });
    }
    let actions = role.actions;
    let mut cursor = 0usize;
    let mut count = 0usize;
    let mut mints = Vec::new();
    let mut seen = HashSet::new();
    while cursor < actions.len() {
        let truncated = SwigDecodeError::TruncatedAction { offset: cursor };
        let permission = u16_at(actions, cursor).ok_or(truncated)?;
        let length = u16_at(actions, cursor + 2).ok_or(truncated)?;
        let boundary = u32_at(actions, cursor + 4).ok_or(truncated)? as usize;
        let start = cursor + ACTION_HEADER_LEN;
        let end = start + usize::from(length);
        let payload = actions.get(start..end).ok_or(truncated)?;
        if boundary != end {
            return Err(SwigDecodeError::BadActionBoundary { offset: cursor });
        }
        let budget = match permission {
            0 | 28.. => return Err(SwigDecodeError::UnknownPermission(permission)),
            PERMISSION_ALL | PERMISSION_MANAGE_AUTHORITY | PERMISSION_ALL_BUT_MANAGE_AUTHORITY => {
                return Err(SwigDecodeError::UnboundedRole(permission))
            }
            PERMISSION_TOKEN_LIMIT => Some(token_limit(payload, length)?),
            PERMISSION_TOKEN_RECURRING_LIMIT => Some(token_recurring_limit(payload, length, slot)?),
            _ => None,
        };
        if let Some(budget) = budget {
            if !seen.insert(budget.mint) {
                return Err(SwigDecodeError::DuplicateMintLimit(budget.mint));
            }
            mints.push(budget);
        }
        count += 1;
        cursor = end;
    }
    if count != usize::from(role.num_actions) {
        return Err(SwigDecodeError::ActionCount {
            declared: role.num_actions,
            found: count,
        });
    }
    // Swig sets no priority fee cap, so the mirror allows none.
    Ok(PolicyRecord {
        mints,
        max_priority_fee_lamports: 0,
    })
}

fn token_limit(payload: &[u8], length: u16) -> Result<MintBudget, SwigDecodeError> {
    let wrong = SwigDecodeError::ActionLength {
        permission: PERMISSION_TOKEN_LIMIT,
        length,
    };
    if payload.len() != 40 {
        return Err(wrong);
    }
    let mint = address_at(payload, 0).ok_or(wrong)?;
    let current = u64_at(payload, 32).ok_or(wrong)?;
    Ok(MintBudget {
        mint,
        per_payment_limit: current,
        available: current,
        committed: 0,
        settled: 0,
        window_slots: None,
    })
}

/// The program refills `current` to `limit` on the first spend more than `window` slots after
/// `last_reset`, so that refill is already due at `slot`.
fn token_recurring_limit(
    payload: &[u8],
    length: u16,
    slot: Slot,
) -> Result<MintBudget, SwigDecodeError> {
    let wrong = SwigDecodeError::ActionLength {
        permission: PERMISSION_TOKEN_RECURRING_LIMIT,
        length,
    };
    if payload.len() != 64 {
        return Err(wrong);
    }
    let mint = address_at(payload, 0).ok_or(wrong)?;
    let window = u64_at(payload, 32).ok_or(wrong)?;
    let limit = u64_at(payload, 40).ok_or(wrong)?;
    let current = u64_at(payload, 48).ok_or(wrong)?;
    let last_reset = u64_at(payload, 56).ok_or(wrong)?;
    if window == 0 {
        return Err(SwigDecodeError::ZeroWindow(mint));
    }
    if current > limit {
        return Err(SwigDecodeError::CurrentExceedsLimit(mint));
    }
    let available = if slot.0.saturating_sub(last_reset) > window {
        limit
    } else {
        current
    };
    Ok(MintBudget {
        mint,
        per_payment_limit: limit,
        available,
        committed: 0,
        settled: limit - available,
        window_slots: Some(window),
    })
}
