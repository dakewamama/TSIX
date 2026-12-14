use crate::errors::Error;
use crate::state::{
    checked_add, checked_sub, Grant, GrantKey, PaymentId, PaymentReceipt, Policy, PolicyId, Pubkey,
    ReceiptKey, Session, SessionId, SessionKey, SessionStatus, Timestamp, TokenProgram, WorldState,
    POLICY_VERSION,
};

/// Complete instruction set mirroring SpendingAuthority/Transitions.lean 1:1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Instruction {
    InitializePolicy {
        owner: Pubkey,
        policy_id: PolicyId,
        mint: Pubkey,
        vault: Pubkey,
        lifetime_limit: u64,
        token_program: TokenProgram,
        bump: u8,
    },
    Deposit {
        caller: Pubkey,
        mint: Pubkey,
        amount: u64,
        token_program: TokenProgram,
    },
    GrantAgent {
        caller: Pubkey,
        agent: Pubkey,
        recipient_token_account: Pubkey,
        recipient_mint: Pubkey,
        token_program: TokenProgram,
        grant_limit: u64,
        bump: u8,
    },
    DirectPay {
        caller: Pubkey,
        agent: Pubkey,
        payment_id: PaymentId,
        mint: Pubkey,
        recipient_token_account: Pubkey,
        amount: u64,
        token_program: TokenProgram,
        receipt_bump: u8,
    },
    ReserveSession {
        caller: Pubkey,
        agent: Pubkey,
        session_id: SessionId,
        maximum: u64,
        expires_at: Timestamp,
        now: Timestamp,
        session_bump: u8,
    },
    SettleSession {
        caller: Pubkey,
        agent: Pubkey,
        session_id: SessionId,
        mint: Pubkey,
        recipient_token_account: Pubkey,
        amount: u64,
        now: Timestamp,
        token_program: TokenProgram,
    },
    RevokeAgent {
        caller: Pubkey,
        agent: Pubkey,
    },
    CloseSession {
        caller: Pubkey,
        agent: Pubkey,
        session_id: SessionId,
        now: Timestamp,
    },
    WithdrawUnreserved {
        caller: Pubkey,
        mint: Pubkey,
        amount: u64,
        token_program: TokenProgram,
    },
    StrayDeposit {
        amount: u64,
    },
}

/// IX-01: Initialize the organization spending policy for a legacy SPL mint and vault.
#[allow(clippy::too_many_arguments)]
pub fn initialize_policy(
    s: &WorldState,
    owner: Pubkey,
    policy_id: PolicyId,
    mint: Pubkey,
    vault: Pubkey,
    lifetime_limit: u64,
    token_program: TokenProgram,
    bump: u8,
) -> Result<WorldState, Error> {
    if s.policy.is_some() {
        return Err(Error::PolicyAlreadyInitialized);
    }
    if s.vault_balance != 0
        || !s.grants.is_empty()
        || !s.sessions.is_empty()
        || !s.receipts.is_empty()
    {
        return Err(Error::InvalidInitialState);
    }
    if token_program != TokenProgram::LegacySpl {
        return Err(Error::UnsupportedTokenProgram);
    }
    if lifetime_limit == 0 {
        return Err(Error::InvalidLimit);
    }
    let policy = Policy {
        owner,
        policy_id,
        mint,
        vault,
        lifetime_limit,
        spent: 0,
        reserved: 0,
        version: POLICY_VERSION,
        bump,
    };
    let mut next = s.clone();
    next.policy = Some(policy);
    Ok(next)
}

/// IX-02: Owner deposits legacy SPL tokens of the policy mint into the policy vault.
pub fn deposit(
    s: &WorldState,
    caller: Pubkey,
    mint: Pubkey,
    amount: u64,
    token_program: TokenProgram,
) -> Result<WorldState, Error> {
    let policy = s.policy.as_ref().ok_or(Error::PolicyNotInitialized)?;
    if caller != policy.owner {
        return Err(Error::Unauthorized);
    }
    if token_program != TokenProgram::LegacySpl {
        return Err(Error::UnsupportedTokenProgram);
    }
    if mint != policy.mint {
        return Err(Error::InvalidMint);
    }
    if amount == 0 {
        return Err(Error::InvalidAmount);
    }
    let new_vault_balance = checked_add(s.vault_balance, amount)?;
    let mut next = s.clone();
    next.vault_balance = new_vault_balance;
    Ok(next)
}

/// IX-03: Owner creates an active spending grant for an agent pinned to a recipient token account.
#[allow(clippy::too_many_arguments)]
pub fn grant_agent(
    s: &WorldState,
    caller: Pubkey,
    agent: Pubkey,
    recipient_token_account: Pubkey,
    recipient_mint: Pubkey,
    token_program: TokenProgram,
    grant_limit: u64,
    bump: u8,
) -> Result<WorldState, Error> {
    let policy = s.policy.as_ref().ok_or(Error::PolicyNotInitialized)?;
    if caller != policy.owner {
        return Err(Error::Unauthorized);
    }
    if token_program != TokenProgram::LegacySpl {
        return Err(Error::UnsupportedTokenProgram);
    }
    if recipient_mint != policy.mint {
        return Err(Error::InvalidMint);
    }
    if recipient_token_account == policy.vault {
        return Err(Error::InvalidRecipient);
    }
    if grant_limit == 0 {
        return Err(Error::InvalidLimit);
    }
    let gk = GrantKey {
        policy: policy.key(),
        agent,
    };
    if s.find_grant(&gk).is_some() {
        return Err(Error::GrantAlreadyExists);
    }
    let new_grant = Grant {
        policy: policy.key(),
        agent,
        recipient_token_account,
        lifetime_limit: grant_limit,
        spent: 0,
        reserved: 0,
        active: true,
        bump,
    };
    let mut next = s.clone();
    next.grants.push(new_grant);
    Ok(next)
}

/// IX-04: Agent executes a direct payment to its pinned recipient with permanent replay protection.
/// Checks grant.active strictly before receipt uniqueness.
#[allow(clippy::too_many_arguments)]
pub fn direct_pay(
    s: &WorldState,
    caller: Pubkey,
    agent: Pubkey,
    payment_id: PaymentId,
    mint: Pubkey,
    recipient_token_account: Pubkey,
    amount: u64,
    token_program: TokenProgram,
    receipt_bump: u8,
) -> Result<WorldState, Error> {
    let policy = s.policy.as_ref().ok_or(Error::PolicyNotInitialized)?;
    if token_program != TokenProgram::LegacySpl {
        return Err(Error::UnsupportedTokenProgram);
    }
    if mint != policy.mint {
        return Err(Error::InvalidMint);
    }
    if caller != agent {
        return Err(Error::Unauthorized);
    }
    let gk = GrantKey {
        policy: policy.key(),
        agent,
    };
    let grant = s.find_grant(&gk).ok_or(Error::GrantNotFound)?;
    if !grant.active {
        return Err(Error::GrantInactive);
    }
    if recipient_token_account != grant.recipient_token_account {
        return Err(Error::InvalidRecipient);
    }
    if amount == 0 {
        return Err(Error::InvalidAmount);
    }
    let rk = ReceiptKey {
        grant: gk,
        payment_id,
    };
    if s.find_receipt(&rk).is_some() {
        return Err(Error::PaymentIdAlreadyUsed);
    }
    let policy_used = checked_add(policy.spent, policy.reserved)?;
    let org_remaining = checked_sub(policy.lifetime_limit, policy_used)?;
    if amount > org_remaining {
        return Err(Error::OrgLimitExceeded);
    }
    let grant_used = checked_add(grant.spent, grant.reserved)?;
    let grant_remaining = checked_sub(grant.lifetime_limit, grant_used)?;
    if amount > grant_remaining {
        return Err(Error::GrantLimitExceeded);
    }
    let unreserved = checked_sub(s.vault_balance, policy.reserved)?;
    if amount > unreserved {
        return Err(Error::InsufficientUnreservedLiquidity);
    }
    let new_policy_spent = checked_add(policy.spent, amount)?;
    let new_grant_spent = checked_add(grant.spent, amount)?;
    let new_vault_balance = checked_sub(s.vault_balance, amount)?;

    let mut updated_policy = policy.clone();
    updated_policy.spent = new_policy_spent;
    let mut updated_grant = grant.clone();
    updated_grant.spent = new_grant_spent;
    let receipt = PaymentReceipt {
        grant: gk,
        payment_id,
        recipient_token_account: grant.recipient_token_account,
        amount,
        bump: receipt_bump,
    };

    let mut next = s.clone();
    next.policy = Some(updated_policy);
    next.vault_balance = new_vault_balance;
    next.grants = WorldState::update_grant(&s.grants, updated_grant);
    next.receipts.push(receipt);
    Ok(next)
}

/// IX-05: Agent opens a bounded spending session reserving maximum against org cap, grant cap,
/// and unreserved vault liquidity. Checks grant.active before session id uniqueness and requires
/// expires_at > now.
#[allow(clippy::too_many_arguments)]
pub fn reserve_session(
    s: &WorldState,
    caller: Pubkey,
    agent: Pubkey,
    session_id: SessionId,
    maximum: u64,
    expires_at: Timestamp,
    now: Timestamp,
    session_bump: u8,
) -> Result<WorldState, Error> {
    let policy = s.policy.as_ref().ok_or(Error::PolicyNotInitialized)?;
    if caller != agent {
        return Err(Error::Unauthorized);
    }
    let gk = GrantKey {
        policy: policy.key(),
        agent,
    };
    let grant = s.find_grant(&gk).ok_or(Error::GrantNotFound)?;
    if !grant.active {
        return Err(Error::GrantInactive);
    }
    if maximum == 0 {
        return Err(Error::InvalidAmount);
    }
    if expires_at <= now {
        return Err(Error::InvalidExpiry);
    }
    let sk = SessionKey {
        grant: gk,
        session_id,
    };
    if s.find_session(&sk).is_some() {
        return Err(Error::SessionIdAlreadyUsed);
    }
    let policy_used = checked_add(policy.spent, policy.reserved)?;
    let org_remaining = checked_sub(policy.lifetime_limit, policy_used)?;
    if maximum > org_remaining {
        return Err(Error::OrgLimitExceeded);
    }
    let grant_used = checked_add(grant.spent, grant.reserved)?;
    let grant_remaining = checked_sub(grant.lifetime_limit, grant_used)?;
    if maximum > grant_remaining {
        return Err(Error::GrantLimitExceeded);
    }
    let unreserved = checked_sub(s.vault_balance, policy.reserved)?;
    if maximum > unreserved {
        return Err(Error::InsufficientUnreservedLiquidity);
    }
    let new_policy_reserved = checked_add(policy.reserved, maximum)?;
    let new_grant_reserved = checked_add(grant.reserved, maximum)?;

    let mut updated_policy = policy.clone();
    updated_policy.reserved = new_policy_reserved;
    let mut updated_grant = grant.clone();
    updated_grant.reserved = new_grant_reserved;
    let sess = Session {
        grant: gk,
        session_id,
        maximum,
        settled_amount: 0,
        expires_at,
        status: SessionStatus::Open,
        bump: session_bump,
    };

    let mut next = s.clone();
    next.policy = Some(updated_policy);
    next.grants = WorldState::update_grant(&s.grants, updated_grant);
    next.sessions.push(sess);
    Ok(next)
}

/// IX-06: Agent settles an Open session strictly before expires_at, transferring amount to the
/// pinned recipient and releasing the full reservation. Allowed even after grant revocation.
#[allow(clippy::too_many_arguments)]
pub fn settle_session(
    s: &WorldState,
    caller: Pubkey,
    agent: Pubkey,
    session_id: SessionId,
    mint: Pubkey,
    recipient_token_account: Pubkey,
    amount: u64,
    now: Timestamp,
    token_program: TokenProgram,
) -> Result<WorldState, Error> {
    let policy = s.policy.as_ref().ok_or(Error::PolicyNotInitialized)?;
    if token_program != TokenProgram::LegacySpl {
        return Err(Error::UnsupportedTokenProgram);
    }
    if mint != policy.mint {
        return Err(Error::InvalidMint);
    }
    if caller != agent {
        return Err(Error::Unauthorized);
    }
    let gk = GrantKey {
        policy: policy.key(),
        agent,
    };
    let grant = s.find_grant(&gk).ok_or(Error::GrantNotFound)?;
    if recipient_token_account != grant.recipient_token_account {
        return Err(Error::InvalidRecipient);
    }
    let sk = SessionKey {
        grant: gk,
        session_id,
    };
    let sess = s.find_session(&sk).ok_or(Error::SessionNotFound)?;
    if sess.status != SessionStatus::Open {
        return Err(Error::SessionNotOpen);
    }
    if now >= sess.expires_at {
        return Err(Error::SessionExpired);
    }
    if amount == 0 {
        return Err(Error::InvalidAmount);
    }
    if amount > sess.maximum {
        return Err(Error::ExceedsSessionMaximum);
    }
    let new_policy_reserved = checked_sub(policy.reserved, sess.maximum)?;
    let new_policy_spent = checked_add(policy.spent, amount)?;
    let new_grant_reserved = checked_sub(grant.reserved, sess.maximum)?;
    let new_grant_spent = checked_add(grant.spent, amount)?;
    let new_vault_balance = checked_sub(s.vault_balance, amount)?;

    let mut updated_policy = policy.clone();
    updated_policy.spent = new_policy_spent;
    updated_policy.reserved = new_policy_reserved;
    let mut updated_grant = grant.clone();
    updated_grant.spent = new_grant_spent;
    updated_grant.reserved = new_grant_reserved;
    let mut updated_session = sess.clone();
    updated_session.settled_amount = amount;
    updated_session.status = SessionStatus::Settled;

    let mut next = s.clone();
    next.policy = Some(updated_policy);
    next.vault_balance = new_vault_balance;
    next.grants = WorldState::update_grant(&s.grants, updated_grant);
    next.sessions = WorldState::update_session(&s.sessions, updated_session);
    Ok(next)
}

/// IX-07: Owner revokes an agent grant without modifying existing open sessions or reservations.
/// Idempotent on already revoked grants.
pub fn revoke_agent(s: &WorldState, caller: Pubkey, agent: Pubkey) -> Result<WorldState, Error> {
    let policy = s.policy.as_ref().ok_or(Error::PolicyNotInitialized)?;
    if caller != policy.owner {
        return Err(Error::Unauthorized);
    }
    let gk = GrantKey {
        policy: policy.key(),
        agent,
    };
    let grant = s.find_grant(&gk).ok_or(Error::GrantNotFound)?;
    let mut updated_grant = grant.clone();
    updated_grant.active = false;

    let mut next = s.clone();
    next.grants = WorldState::update_grant(&s.grants, updated_grant);
    Ok(next)
}

/// IX-08: Close an Open session and release its reservation. Owner may close at any time;
/// any caller may close at or after expires_at. Allowed even after grant revocation.
pub fn close_session(
    s: &WorldState,
    caller: Pubkey,
    agent: Pubkey,
    session_id: SessionId,
    now: Timestamp,
) -> Result<WorldState, Error> {
    let policy = s.policy.as_ref().ok_or(Error::PolicyNotInitialized)?;
    let gk = GrantKey {
        policy: policy.key(),
        agent,
    };
    let grant = s.find_grant(&gk).ok_or(Error::GrantNotFound)?;
    let sk = SessionKey {
        grant: gk,
        session_id,
    };
    let sess = s.find_session(&sk).ok_or(Error::SessionNotFound)?;
    if sess.status != SessionStatus::Open {
        return Err(Error::SessionNotOpen);
    }
    if !(caller == policy.owner || now >= sess.expires_at) {
        return Err(Error::Unauthorized);
    }
    let new_policy_reserved = checked_sub(policy.reserved, sess.maximum)?;
    let new_grant_reserved = checked_sub(grant.reserved, sess.maximum)?;

    let mut updated_policy = policy.clone();
    updated_policy.reserved = new_policy_reserved;
    let mut updated_grant = grant.clone();
    updated_grant.reserved = new_grant_reserved;
    let mut updated_session = sess.clone();
    updated_session.status = SessionStatus::Closed;

    let mut next = s.clone();
    next.policy = Some(updated_policy);
    next.grants = WorldState::update_grant(&s.grants, updated_grant);
    next.sessions = WorldState::update_session(&s.sessions, updated_session);
    Ok(next)
}

/// IX-09: Owner withdraws unreserved legacy SPL liquidity of the policy mint from the vault.
pub fn withdraw_unreserved(
    s: &WorldState,
    caller: Pubkey,
    mint: Pubkey,
    amount: u64,
    token_program: TokenProgram,
) -> Result<WorldState, Error> {
    let policy = s.policy.as_ref().ok_or(Error::PolicyNotInitialized)?;
    if caller != policy.owner {
        return Err(Error::Unauthorized);
    }
    if token_program != TokenProgram::LegacySpl {
        return Err(Error::UnsupportedTokenProgram);
    }
    if mint != policy.mint {
        return Err(Error::InvalidMint);
    }
    if amount == 0 {
        return Err(Error::InvalidAmount);
    }
    let unreserved = checked_sub(s.vault_balance, policy.reserved)?;
    if amount > unreserved {
        return Err(Error::InsufficientUnreservedLiquidity);
    }
    let new_vault_balance = checked_sub(s.vault_balance, amount)?;
    let mut next = s.clone();
    next.vault_balance = new_vault_balance;
    Ok(next)
}

/// ENV: External direct SPL transfer into an initialized policy vault.
/// Never alters policy limits, spent, reserved, or grants.
pub fn stray_deposit(s: &WorldState, amount: u64) -> Result<WorldState, Error> {
    let _policy = s.policy.as_ref().ok_or(Error::PolicyNotInitialized)?;
    let new_vault_balance = checked_add(s.vault_balance, amount)?;
    let mut next = s.clone();
    next.vault_balance = new_vault_balance;
    Ok(next)
}

/// Total single-step transition dispatcher matching SpendingAuthority.step 1:1.
pub fn step(s: &WorldState, ix: &Instruction) -> Result<WorldState, Error> {
    match *ix {
        Instruction::InitializePolicy {
            owner,
            policy_id,
            mint,
            vault,
            lifetime_limit,
            token_program,
            bump,
        } => initialize_policy(
            s,
            owner,
            policy_id,
            mint,
            vault,
            lifetime_limit,
            token_program,
            bump,
        ),
        Instruction::Deposit {
            caller,
            mint,
            amount,
            token_program,
        } => deposit(s, caller, mint, amount, token_program),
        Instruction::GrantAgent {
            caller,
            agent,
            recipient_token_account,
            recipient_mint,
            token_program,
            grant_limit,
            bump,
        } => grant_agent(
            s,
            caller,
            agent,
            recipient_token_account,
            recipient_mint,
            token_program,
            grant_limit,
            bump,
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
        } => direct_pay(
            s,
            caller,
            agent,
            payment_id,
            mint,
            recipient_token_account,
            amount,
            token_program,
            receipt_bump,
        ),
        Instruction::ReserveSession {
            caller,
            agent,
            session_id,
            maximum,
            expires_at,
            now,
            session_bump,
        } => reserve_session(
            s,
            caller,
            agent,
            session_id,
            maximum,
            expires_at,
            now,
            session_bump,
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
        } => settle_session(
            s,
            caller,
            agent,
            session_id,
            mint,
            recipient_token_account,
            amount,
            now,
            token_program,
        ),
        Instruction::RevokeAgent { caller, agent } => revoke_agent(s, caller, agent),
        Instruction::CloseSession {
            caller,
            agent,
            session_id,
            now,
        } => close_session(s, caller, agent, session_id, now),
        Instruction::WithdrawUnreserved {
            caller,
            mint,
            amount,
            token_program,
        } => withdraw_unreserved(s, caller, mint, amount, token_program),
        Instruction::StrayDeposit { amount } => stray_deposit(s, amount),
    }
}

/// Multi-step trace execution matching SpendingAuthority.execTrace 1:1.
pub fn exec_trace(initial: &WorldState, instructions: &[Instruction]) -> Result<WorldState, Error> {
    let mut state = initial.clone();
    for ix in instructions {
        state = step(&state, ix)?;
    }
    Ok(state)
}
