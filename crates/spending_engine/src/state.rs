use crate::errors::Error;

pub type Pubkey = [u8; 32];
pub type PolicyId = u64;
pub type PaymentId = u64;
pub type SessionId = u64;
pub type Timestamp = i64;

pub const POLICY_VERSION: u8 = 1;

/// Checked unsigned 64-bit addition returning ArithmeticOverflow on overflow.
pub fn checked_add(a: u64, b: u64) -> Result<u64, Error> {
    a.checked_add(b).ok_or(Error::ArithmeticOverflow)
}

/// Checked unsigned 64-bit subtraction returning ArithmeticOverflow on underflow.
pub fn checked_sub(a: u64, b: u64) -> Result<u64, Error> {
    a.checked_sub(b).ok_or(Error::ArithmeticOverflow)
}

/// Token program discriminator. Only LegacySpl is accepted by this protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenProgram {
    LegacySpl,
    Token2022,
    Other(Pubkey),
}

/// Lifecycle state of a spending session. Settled and Closed are terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionStatus {
    Open,
    Settled,
    Closed,
}

/// Canonical PDA seed tuple for Policy: ["policy", owner, policy_id].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PolicyKey {
    pub owner: Pubkey,
    pub policy_id: PolicyId,
}

/// Canonical PDA seed tuple for Grant: ["grant", policy, agent].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GrantKey {
    pub policy: PolicyKey,
    pub agent: Pubkey,
}

/// Canonical PDA seed tuple for Session: ["session", grant, session_id].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionKey {
    pub grant: GrantKey,
    pub session_id: SessionId,
}

/// Canonical PDA seed tuple for PaymentReceipt: ["receipt", grant, payment_id].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ReceiptKey {
    pub grant: GrantKey,
    pub payment_id: PaymentId,
}

/// Organization-level shared spending policy account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    pub owner: Pubkey,
    pub policy_id: PolicyId,
    pub mint: Pubkey,
    pub vault: Pubkey,
    pub lifetime_limit: u64,
    pub spent: u64,
    pub reserved: u64,
    pub version: u8,
    pub bump: u8,
}

impl Policy {
    pub fn key(&self) -> PolicyKey {
        PolicyKey {
            owner: self.owner,
            policy_id: self.policy_id,
        }
    }
}

/// Per-agent spending grant pinned to a single recipient token account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub policy: PolicyKey,
    pub agent: Pubkey,
    pub recipient_token_account: Pubkey,
    pub lifetime_limit: u64,
    pub spent: u64,
    pub reserved: u64,
    pub active: bool,
    pub bump: u8,
}

impl Grant {
    pub fn key(&self) -> GrantKey {
        GrantKey {
            policy: self.policy,
            agent: self.agent,
        }
    }
}

/// Bounded spending session reserving up to maximum until expires_at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub grant: GrantKey,
    pub session_id: SessionId,
    pub maximum: u64,
    pub settled_amount: u64,
    pub expires_at: Timestamp,
    pub status: SessionStatus,
    pub bump: u8,
}

impl Session {
    pub fn key(&self) -> SessionKey {
        SessionKey {
            grant: self.grant,
            session_id: self.session_id,
        }
    }
}

/// Permanent replay-protection receipt recorded for each direct payment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentReceipt {
    pub grant: GrantKey,
    pub payment_id: PaymentId,
    pub recipient_token_account: Pubkey,
    pub amount: u64,
    pub bump: u8,
}

impl PaymentReceipt {
    pub fn key(&self) -> ReceiptKey {
        ReceiptKey {
            grant: self.grant,
            payment_id: self.payment_id,
        }
    }
}

/// Complete deterministic world state for one spending policy and its vault balance.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorldState {
    pub policy: Option<Policy>,
    pub vault_balance: u64,
    pub grants: Vec<Grant>,
    pub sessions: Vec<Session>,
    pub receipts: Vec<PaymentReceipt>,
}

/// Named invariant violation reported by WorldState::check_well_formed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvariantViolation {
    UninitializedStateNotEmpty,
    PolicyInvalidLifetimeLimit,
    PolicyInvalidVersion,
    GrantInvalidLifetimeLimit,
    GrantPolicyMismatch,
    GrantRecipientEqualsVault,
    DuplicateGrantKey,
    SessionInvalidMaximum,
    SessionInvalidSettledAmount,
    SessionOrphanedGrant,
    DuplicateSessionKey,
    ReceiptInvalidAmount,
    ReceiptOrphanedGrant,
    DuplicateReceiptKey,
    OrgCapExceeded,
    GrantCapExceeded,
    SpentConservationBroken,
    ReservedConservationBroken,
    OpenSessionConservationBroken,
    SolvencyBroken,
}

impl WorldState {
    pub fn empty() -> Self {
        Self {
            policy: None,
            vault_balance: 0,
            grants: Vec::new(),
            sessions: Vec::new(),
            receipts: Vec::new(),
        }
    }

    pub fn find_grant(&self, key: &GrantKey) -> Option<&Grant> {
        self.grants.iter().find(|g| g.key() == *key)
    }

    pub fn find_session(&self, key: &SessionKey) -> Option<&Session> {
        self.sessions.iter().find(|s| s.key() == *key)
    }

    pub fn find_receipt(&self, key: &ReceiptKey) -> Option<&PaymentReceipt> {
        self.receipts.iter().find(|r| r.key() == *key)
    }

    pub fn update_grant(grants: &[Grant], updated: Grant) -> Vec<Grant> {
        let mut out = grants.to_vec();
        for g in &mut out {
            if g.key() == updated.key() {
                *g = updated;
                break;
            }
        }
        out
    }

    pub fn update_session(sessions: &[Session], updated: Session) -> Vec<Session> {
        let mut out = sessions.to_vec();
        for s in &mut out {
            if s.key() == updated.key() {
                *s = updated;
                break;
            }
        }
        out
    }

    pub fn sum_grant_spent(&self) -> u128 {
        self.grants.iter().map(|g| u128::from(g.spent)).sum()
    }

    pub fn sum_grant_reserved(&self) -> u128 {
        self.grants.iter().map(|g| u128::from(g.reserved)).sum()
    }

    pub fn sum_open_sessions_for_grant(&self, gk: &GrantKey) -> u128 {
        self.sessions
            .iter()
            .filter(|s| s.grant == *gk && s.status == SessionStatus::Open)
            .map(|s| u128::from(s.maximum))
            .sum()
    }

    /// Executable mirror of WellFormed in SpendingAuthority/Invariants.lean.
    /// Verifies all 6 global invariant families over the current WorldState.
    pub fn check_well_formed(&self) -> Result<(), InvariantViolation> {
        let Some(policy) = &self.policy else {
            if self.vault_balance != 0
                || !self.grants.is_empty()
                || !self.sessions.is_empty()
                || !self.receipts.is_empty()
            {
                return Err(InvariantViolation::UninitializedStateNotEmpty);
            }
            return Ok(());
        };

        // 1. Bounds (Policy)
        if policy.lifetime_limit == 0 {
            return Err(InvariantViolation::PolicyInvalidLifetimeLimit);
        }
        if policy.version != POLICY_VERSION {
            return Err(InvariantViolation::PolicyInvalidVersion);
        }

        // 2. Relational integrity, uniqueness, bounds, and caps on Grants
        for (i, g) in self.grants.iter().enumerate() {
            if g.lifetime_limit == 0 {
                return Err(InvariantViolation::GrantInvalidLifetimeLimit);
            }
            if g.policy != policy.key() {
                return Err(InvariantViolation::GrantPolicyMismatch);
            }
            if g.recipient_token_account == policy.vault {
                return Err(InvariantViolation::GrantRecipientEqualsVault);
            }
            for other in &self.grants[i + 1..] {
                if other.key() == g.key() {
                    return Err(InvariantViolation::DuplicateGrantKey);
                }
            }
            // 4. Grant cap
            if u128::from(g.spent) + u128::from(g.reserved) > u128::from(g.lifetime_limit) {
                return Err(InvariantViolation::GrantCapExceeded);
            }
        }

        // 2. Relational integrity, uniqueness, and bounds on Sessions
        for (i, sess) in self.sessions.iter().enumerate() {
            if sess.maximum == 0 {
                return Err(InvariantViolation::SessionInvalidMaximum);
            }
            match sess.status {
                SessionStatus::Open | SessionStatus::Closed => {
                    if sess.settled_amount != 0 {
                        return Err(InvariantViolation::SessionInvalidSettledAmount);
                    }
                }
                SessionStatus::Settled => {
                    if sess.settled_amount == 0 || sess.settled_amount > sess.maximum {
                        return Err(InvariantViolation::SessionInvalidSettledAmount);
                    }
                }
            }
            if self.find_grant(&sess.grant).is_none() {
                return Err(InvariantViolation::SessionOrphanedGrant);
            }
            for other in &self.sessions[i + 1..] {
                if other.key() == sess.key() {
                    return Err(InvariantViolation::DuplicateSessionKey);
                }
            }
        }

        // 2. Relational integrity, uniqueness, and bounds on PaymentReceipts
        for (i, r) in self.receipts.iter().enumerate() {
            if r.amount == 0 {
                return Err(InvariantViolation::ReceiptInvalidAmount);
            }
            if self.find_grant(&r.grant).is_none() {
                return Err(InvariantViolation::ReceiptOrphanedGrant);
            }
            for other in &self.receipts[i + 1..] {
                if other.key() == r.key() {
                    return Err(InvariantViolation::DuplicateReceiptKey);
                }
            }
        }

        // 3. Org cap
        if u128::from(policy.spent) + u128::from(policy.reserved)
            > u128::from(policy.lifetime_limit)
        {
            return Err(InvariantViolation::OrgCapExceeded);
        }

        // 5. Conservation
        if self.sum_grant_spent() != u128::from(policy.spent) {
            return Err(InvariantViolation::SpentConservationBroken);
        }
        if self.sum_grant_reserved() != u128::from(policy.reserved) {
            return Err(InvariantViolation::ReservedConservationBroken);
        }
        for g in &self.grants {
            if self.sum_open_sessions_for_grant(&g.key()) != u128::from(g.reserved) {
                return Err(InvariantViolation::OpenSessionConservationBroken);
            }
        }

        // 6. Solvency
        if policy.reserved > self.vault_balance {
            return Err(InvariantViolation::SolvencyBroken);
        }

        Ok(())
    }
}
