use core::fmt;

use crate::errors::Error;
use crate::state::{PaymentId, PolicyId, Pubkey, SessionId, Timestamp, TokenProgram, WorldState};
use crate::transitions::{
    close_session, deposit, direct_pay, grant_agent, initialize_policy, reserve_session,
    revoke_agent, settle_session, withdraw_unreserved,
};

/// Canonical Solana legacy SPL Token program ID:
/// TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA
pub const LEGACY_SPL_TOKEN_PROGRAM_ID: Pubkey = [
    6, 221, 246, 225, 215, 101, 161, 147, 217, 203, 225, 70, 206, 235, 121, 172, 28, 180, 133, 237,
    95, 91, 55, 145, 58, 140, 245, 133, 126, 255, 0, 169,
];

/// Canonical Solana Token-2022 program ID (explicitly rejected by this protocol):
/// TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb
pub const TOKEN_2022_PROGRAM_ID: Pubkey = [
    6, 221, 246, 225, 238, 117, 143, 222, 24, 66, 93, 188, 228, 108, 205, 218, 182, 26, 252, 77,
    131, 185, 13, 39, 254, 189, 249, 40, 216, 161, 139, 252,
];

/// Canonical PDA seed prefixes.
pub const POLICY_SEED: &[u8] = b"policy";
pub const GRANT_SEED: &[u8] = b"grant";
pub const SESSION_SEED: &[u8] = b"session";
pub const RECEIPT_SEED: &[u8] = b"receipt";

/// Anchor 8-byte account discriminators: sha256("account:<Name>")[0..8].
pub const DISCRIMINATOR_LEN: usize = 8;
pub const POLICY_DISCRIMINATOR: [u8; 8] = [222, 135, 7, 163, 235, 177, 33, 68];
pub const GRANT_DISCRIMINATOR: [u8; 8] = [161, 166, 11, 205, 204, 135, 205, 54];
pub const SESSION_DISCRIMINATOR: [u8; 8] = [243, 81, 72, 115, 214, 188, 72, 144];
pub const PAYMENT_RECEIPT_DISCRIMINATOR: [u8; 8] = [168, 198, 209, 4, 60, 235, 126, 109];

/// Exact Borsh-serialized Anchor account sizes including the 8-byte discriminator.
/// Policy: 8 + owner(32) + policy_id(8) + mint(32) + vault(32) + lifetime_limit(8)
///         + spent(8) + reserved(8) + version(1) + bump(1) = 138
pub const POLICY_SPACE: usize = DISCRIMINATOR_LEN + 32 + 8 + 32 + 32 + 8 + 8 + 8 + 1 + 1;
/// Grant: 8 + policy(32) + agent(32) + recipient_token_account(32) + lifetime_limit(8)
///        + spent(8) + reserved(8) + active(1) + bump(1) = 130
pub const GRANT_SPACE: usize = DISCRIMINATOR_LEN + 32 + 32 + 32 + 8 + 8 + 8 + 1 + 1;
/// Session: 8 + grant(32) + session_id(8) + maximum(8) + settled_amount(8)
///          + expires_at(8) + status(1) + bump(1) = 74
pub const SESSION_SPACE: usize = DISCRIMINATOR_LEN + 32 + 8 + 8 + 8 + 8 + 1 + 1;
/// PaymentReceipt: 8 + grant(32) + payment_id(8) + recipient_token_account(32)
///                 + amount(8) + bump(1) = 89
pub const PAYMENT_RECEIPT_SPACE: usize = DISCRIMINATOR_LEN + 32 + 8 + 32 + 8 + 1;

/// Classifies a Solana token program public key into the engine TokenProgram discriminator.
pub fn classify_token_program(program_id: Pubkey) -> TokenProgram {
    if program_id == LEGACY_SPL_TOKEN_PROGRAM_ID {
        TokenProgram::LegacySpl
    } else if program_id == TOKEN_2022_PROGRAM_ID {
        TokenProgram::Token2022
    } else {
        TokenProgram::Other(program_id)
    }
}

/// Canonical PDA seed specification used by the Anchor wrapper layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdaSeedSpec {
    Policy {
        owner: Pubkey,
        policy_id: PolicyId,
        bump: u8,
    },
    Grant {
        policy_pda: Pubkey,
        agent: Pubkey,
        bump: u8,
    },
    Session {
        grant_pda: Pubkey,
        session_id: SessionId,
        bump: u8,
    },
    Receipt {
        grant_pda: Pubkey,
        payment_id: PaymentId,
        bump: u8,
    },
}

impl PdaSeedSpec {
    /// Returns the ordered byte chunks matching Anchor `seeds = [...]` plus canonical bump.
    pub fn seed_bytes(&self) -> Vec<Vec<u8>> {
        match *self {
            Self::Policy {
                owner,
                policy_id,
                bump,
            } => vec![
                POLICY_SEED.to_vec(),
                owner.to_vec(),
                policy_id.to_le_bytes().to_vec(),
                vec![bump],
            ],
            Self::Grant {
                policy_pda,
                agent,
                bump,
            } => vec![
                GRANT_SEED.to_vec(),
                policy_pda.to_vec(),
                agent.to_vec(),
                vec![bump],
            ],
            Self::Session {
                grant_pda,
                session_id,
                bump,
            } => vec![
                SESSION_SEED.to_vec(),
                grant_pda.to_vec(),
                session_id.to_le_bytes().to_vec(),
                vec![bump],
            ],
            Self::Receipt {
                grant_pda,
                payment_id,
                bump,
            } => vec![
                RECEIPT_SEED.to_vec(),
                grant_pda.to_vec(),
                payment_id.to_le_bytes().to_vec(),
                vec![bump],
            ],
        }
    }
}

/// Wrapper-layer account validation and CPI execution error taxonomy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    MissingRequiredSignature,
    AccountNotWritable,
    InvalidProgramOwner,
    InvalidAccountDiscriminator,
    InvalidPdaAddress,
    InvalidPdaBump,
    DuplicateMutableAccount,
    WrongTokenAccountOwner,
    WrongTokenAccountMint,
    WrongTokenAccountProgram,
    WrongVaultAccount,
    NonRentExemptFunding,
    VaultBalanceDrift,
    CpiTransferFailed,
    Engine(Error),
}

impl From<Error> for AdapterError {
    fn from(err: Error) -> Self {
        Self::Engine(err)
    }
}

impl fmt::Display for AdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Engine(e) => write!(f, "Engine({e})"),
            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for AdapterError {}

/// Signer account metadata passed from the Solana runtime context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignerMeta {
    pub key: Pubkey,
    pub is_signer: bool,
}

/// Existing program-owned PDA account metadata validated before executing an instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgramAccountMeta {
    pub key: Pubkey,
    pub owner: Pubkey,
    pub discriminator: [u8; 8],
    pub expected_pda: Pubkey,
    pub bump: u8,
    pub is_writable: bool,
}

/// Target PDA allocation metadata for instructions that create a new PDA account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InitAccountMeta {
    pub key: Pubkey,
    pub expected_pda: Pubkey,
    pub bump: u8,
    pub is_writable: bool,
    pub lamports_supplied: u64,
    pub min_rent_exempt_lamports: u64,
}

/// SPL Token account metadata validated against legacy SPL Token, mint, and owner constraints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenAccountMeta {
    pub key: Pubkey,
    pub owner: Pubkey,
    pub mint: Pubkey,
    pub token_program: Pubkey,
    pub amount: u64,
    pub is_writable: bool,
}

/// SPL Mint metadata validated against legacy SPL Token and decimals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MintMeta {
    pub key: Pubkey,
    pub token_program: Pubkey,
    pub decimals: u8,
}

/// Planned legacy SPL `transfer_checked` CPI generated by the adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplTransferCheckedPlan {
    pub token_program: Pubkey,
    pub source: Pubkey,
    pub mint: Pubkey,
    pub destination: Pubkey,
    pub authority: Pubkey,
    pub amount: u64,
    pub decimals: u8,
    pub policy_signer_seeds: Option<PdaSeedSpec>,
}

/// Planned PDA allocation generated by the adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountInitPlan {
    pub address: Pubkey,
    pub space: usize,
    pub discriminator: [u8; 8],
    pub seeds: PdaSeedSpec,
    pub permanent_replay_lock: bool,
}

/// Structured protocol events emitted by the Anchor wrapper on commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolEvent {
    PolicyInitialized {
        policy: Pubkey,
        owner: Pubkey,
        policy_id: PolicyId,
        mint: Pubkey,
        vault: Pubkey,
        lifetime_limit: u64,
    },
    VaultDeposited {
        policy: Pubkey,
        owner: Pubkey,
        mint: Pubkey,
        amount: u64,
        vault_balance: u64,
    },
    AgentGranted {
        policy: Pubkey,
        grant: Pubkey,
        agent: Pubkey,
        recipient_token_account: Pubkey,
        lifetime_limit: u64,
    },
    DirectPaid {
        policy: Pubkey,
        grant: Pubkey,
        receipt: Pubkey,
        agent: Pubkey,
        payment_id: PaymentId,
        recipient_token_account: Pubkey,
        amount: u64,
    },
    SessionReserved {
        policy: Pubkey,
        grant: Pubkey,
        session: Pubkey,
        agent: Pubkey,
        session_id: SessionId,
        maximum: u64,
        expires_at: Timestamp,
        now: Timestamp,
    },
    SessionSettled {
        policy: Pubkey,
        grant: Pubkey,
        session: Pubkey,
        agent: Pubkey,
        session_id: SessionId,
        recipient_token_account: Pubkey,
        amount: u64,
        released: u64,
        now: Timestamp,
    },
    AgentRevoked {
        policy: Pubkey,
        grant: Pubkey,
        owner: Pubkey,
        agent: Pubkey,
    },
    SessionClosed {
        policy: Pubkey,
        grant: Pubkey,
        session: Pubkey,
        caller: Pubkey,
        session_id: SessionId,
        released: u64,
        now: Timestamp,
    },
    UnreservedWithdrawn {
        policy: Pubkey,
        owner: Pubkey,
        mint: Pubkey,
        amount: u64,
        vault_balance: u64,
    },
}

/// Complete deterministic execution plan produced by the adapter layer before CPI commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionPlan {
    pub next_state: WorldState,
    pub account_init: Option<AccountInitPlan>,
    pub spl_transfer: Option<SplTransferCheckedPlan>,
    pub event: ProtocolEvent,
}

fn require_signer(signer: SignerMeta) -> Result<(), AdapterError> {
    if !signer.is_signer {
        return Err(AdapterError::MissingRequiredSignature);
    }
    Ok(())
}

fn validate_existing_pda(
    program_id: Pubkey,
    acct: ProgramAccountMeta,
    expected_disc: [u8; 8],
    expected_bump: u8,
    must_be_writable: bool,
) -> Result<(), AdapterError> {
    if acct.owner != program_id {
        return Err(AdapterError::InvalidProgramOwner);
    }
    if acct.discriminator != expected_disc {
        return Err(AdapterError::InvalidAccountDiscriminator);
    }
    if acct.key != acct.expected_pda {
        return Err(AdapterError::InvalidPdaAddress);
    }
    if acct.bump != expected_bump {
        return Err(AdapterError::InvalidPdaBump);
    }
    if must_be_writable && !acct.is_writable {
        return Err(AdapterError::AccountNotWritable);
    }
    Ok(())
}

fn validate_init_pda(acct: InitAccountMeta) -> Result<(), AdapterError> {
    if acct.key != acct.expected_pda {
        return Err(AdapterError::InvalidPdaAddress);
    }
    if !acct.is_writable {
        return Err(AdapterError::AccountNotWritable);
    }
    if acct.lamports_supplied < acct.min_rent_exempt_lamports {
        return Err(AdapterError::NonRentExemptFunding);
    }
    Ok(())
}

fn validate_vault_account(
    state: &WorldState,
    vault_token: TokenAccountMeta,
    policy_pda: Pubkey,
    must_be_writable: bool,
) -> Result<(), AdapterError> {
    let policy = state
        .policy
        .as_ref()
        .ok_or(AdapterError::Engine(Error::PolicyNotInitialized))?;
    if vault_token.key != policy.vault {
        return Err(AdapterError::WrongVaultAccount);
    }
    if vault_token.owner != policy_pda {
        return Err(AdapterError::WrongTokenAccountOwner);
    }
    if vault_token.mint != policy.mint {
        return Err(AdapterError::WrongTokenAccountMint);
    }
    if vault_token.token_program != LEGACY_SPL_TOKEN_PROGRAM_ID {
        return Err(AdapterError::WrongTokenAccountProgram);
    }
    if must_be_writable && !vault_token.is_writable {
        return Err(AdapterError::AccountNotWritable);
    }
    if vault_token.amount != state.vault_balance {
        return Err(AdapterError::VaultBalanceDrift);
    }
    Ok(())
}

/// Models Solana transaction atomicity: if the SPL Token CPI fails, state rolls back completely.
pub fn commit_execution_plan(
    previous_state: &WorldState,
    plan: ExecutionPlan,
    cpi_transfer_succeeded: bool,
) -> Result<(WorldState, ProtocolEvent), AdapterError> {
    if plan.spl_transfer.is_some() && !cpi_transfer_succeeded {
        let _ = previous_state;
        return Err(AdapterError::CpiTransferFailed);
    }
    Ok((plan.next_state, plan.event))
}

/// IX-01 adapter: validates owner signer, policy PDA, mint, and vault ATA, then delegates to engine.
#[allow(clippy::too_many_arguments)]
pub fn plan_initialize_policy(
    state: &WorldState,
    owner: SignerMeta,
    policy_init: InitAccountMeta,
    mint: MintMeta,
    vault_token: TokenAccountMeta,
    policy_id: PolicyId,
    lifetime_limit: u64,
) -> Result<ExecutionPlan, AdapterError> {
    require_signer(owner)?;
    validate_init_pda(policy_init)?;
    let tp = classify_token_program(mint.token_program);
    if vault_token.token_program != mint.token_program {
        return Err(AdapterError::WrongTokenAccountProgram);
    }
    if vault_token.mint != mint.key {
        return Err(AdapterError::WrongTokenAccountMint);
    }
    if vault_token.owner != policy_init.key {
        return Err(AdapterError::WrongTokenAccountOwner);
    }
    let next_state = initialize_policy(
        state,
        owner.key,
        policy_id,
        mint.key,
        vault_token.key,
        lifetime_limit,
        tp,
        policy_init.bump,
    )?;
    let seeds = PdaSeedSpec::Policy {
        owner: owner.key,
        policy_id,
        bump: policy_init.bump,
    };
    Ok(ExecutionPlan {
        next_state,
        account_init: Some(AccountInitPlan {
            address: policy_init.key,
            space: POLICY_SPACE,
            discriminator: POLICY_DISCRIMINATOR,
            seeds,
            permanent_replay_lock: true,
        }),
        spl_transfer: None,
        event: ProtocolEvent::PolicyInitialized {
            policy: policy_init.key,
            owner: owner.key,
            policy_id,
            mint: mint.key,
            vault: vault_token.key,
            lifetime_limit,
        },
    })
}

/// IX-02 adapter: validates owner signer, policy PDA, source token account, and vault ATA.
#[allow(clippy::too_many_arguments)]
pub fn plan_deposit(
    state: &WorldState,
    program_id: Pubkey,
    owner: SignerMeta,
    policy_acct: ProgramAccountMeta,
    mint: MintMeta,
    owner_token: TokenAccountMeta,
    vault_token: TokenAccountMeta,
    amount: u64,
) -> Result<ExecutionPlan, AdapterError> {
    require_signer(owner)?;
    let policy = state
        .policy
        .as_ref()
        .ok_or(AdapterError::Engine(Error::PolicyNotInitialized))?;
    validate_existing_pda(
        program_id,
        policy_acct,
        POLICY_DISCRIMINATOR,
        policy.bump,
        false,
    )?;
    validate_vault_account(state, vault_token, policy_acct.key, true)?;
    if owner_token.key == vault_token.key {
        return Err(AdapterError::DuplicateMutableAccount);
    }
    if !owner_token.is_writable {
        return Err(AdapterError::AccountNotWritable);
    }
    if owner_token.owner != owner.key {
        return Err(AdapterError::WrongTokenAccountOwner);
    }
    if owner_token.mint != mint.key {
        return Err(AdapterError::WrongTokenAccountMint);
    }
    if owner_token.token_program != mint.token_program {
        return Err(AdapterError::WrongTokenAccountProgram);
    }
    let tp = classify_token_program(mint.token_program);
    let next_state = deposit(state, owner.key, mint.key, amount, tp)?;
    Ok(ExecutionPlan {
        event: ProtocolEvent::VaultDeposited {
            policy: policy_acct.key,
            owner: owner.key,
            mint: mint.key,
            amount,
            vault_balance: next_state.vault_balance,
        },
        next_state,
        account_init: None,
        spl_transfer: Some(SplTransferCheckedPlan {
            token_program: mint.token_program,
            source: owner_token.key,
            mint: mint.key,
            destination: vault_token.key,
            authority: owner.key,
            amount,
            decimals: mint.decimals,
            policy_signer_seeds: None,
        }),
    })
}

/// IX-03 adapter: validates owner signer, policy PDA, grant PDA, and pinned recipient token account.
#[allow(clippy::too_many_arguments)]
pub fn plan_grant_agent(
    state: &WorldState,
    program_id: Pubkey,
    owner: SignerMeta,
    policy_acct: ProgramAccountMeta,
    grant_init: InitAccountMeta,
    agent: Pubkey,
    recipient_token: TokenAccountMeta,
    grant_limit: u64,
) -> Result<ExecutionPlan, AdapterError> {
    require_signer(owner)?;
    let policy = state
        .policy
        .as_ref()
        .ok_or(AdapterError::Engine(Error::PolicyNotInitialized))?;
    validate_existing_pda(
        program_id,
        policy_acct,
        POLICY_DISCRIMINATOR,
        policy.bump,
        false,
    )?;
    validate_init_pda(grant_init)?;
    let tp = classify_token_program(recipient_token.token_program);
    let next_state = grant_agent(
        state,
        owner.key,
        agent,
        recipient_token.key,
        recipient_token.mint,
        tp,
        grant_limit,
        grant_init.bump,
    )?;
    Ok(ExecutionPlan {
        next_state,
        account_init: Some(AccountInitPlan {
            address: grant_init.key,
            space: GRANT_SPACE,
            discriminator: GRANT_DISCRIMINATOR,
            seeds: PdaSeedSpec::Grant {
                policy_pda: policy_acct.key,
                agent,
                bump: grant_init.bump,
            },
            permanent_replay_lock: true,
        }),
        spl_transfer: None,
        event: ProtocolEvent::AgentGranted {
            policy: policy_acct.key,
            grant: grant_init.key,
            agent,
            recipient_token_account: recipient_token.key,
            lifetime_limit: grant_limit,
        },
    })
}

/// IX-04 adapter: validates agent signer, policy/grant PDAs, vault ATA, recipient ATA, and receipt
/// PDA, delegating to `spending_engine::direct_pay` so `GrantInactive` runs before receipt init.
#[allow(clippy::too_many_arguments)]
pub fn plan_direct_pay(
    state: &WorldState,
    program_id: Pubkey,
    agent_signer: SignerMeta,
    agent: Pubkey,
    policy_acct: ProgramAccountMeta,
    grant_acct: ProgramAccountMeta,
    receipt_init: InitAccountMeta,
    mint: MintMeta,
    vault_token: TokenAccountMeta,
    recipient_token: TokenAccountMeta,
    payment_id: PaymentId,
    amount: u64,
) -> Result<ExecutionPlan, AdapterError> {
    require_signer(agent_signer)?;
    let policy = state
        .policy
        .as_ref()
        .ok_or(AdapterError::Engine(Error::PolicyNotInitialized))?;
    validate_existing_pda(
        program_id,
        policy_acct,
        POLICY_DISCRIMINATOR,
        policy.bump,
        true,
    )?;
    let gk = crate::state::GrantKey {
        policy: policy.key(),
        agent,
    };
    let grant = state
        .find_grant(&gk)
        .ok_or(AdapterError::Engine(Error::GrantNotFound))?;
    validate_existing_pda(
        program_id,
        grant_acct,
        GRANT_DISCRIMINATOR,
        grant.bump,
        true,
    )?;
    validate_vault_account(state, vault_token, policy_acct.key, true)?;
    if recipient_token.key == vault_token.key {
        return Err(AdapterError::DuplicateMutableAccount);
    }
    if !recipient_token.is_writable {
        return Err(AdapterError::AccountNotWritable);
    }
    if recipient_token.mint != mint.key {
        return Err(AdapterError::WrongTokenAccountMint);
    }
    if recipient_token.token_program != mint.token_program {
        return Err(AdapterError::WrongTokenAccountProgram);
    }
    validate_init_pda(receipt_init)?;

    let tp = classify_token_program(mint.token_program);
    let next_state = direct_pay(
        state,
        agent_signer.key,
        agent,
        payment_id,
        mint.key,
        recipient_token.key,
        amount,
        tp,
        receipt_init.bump,
    )?;
    Ok(ExecutionPlan {
        next_state,
        account_init: Some(AccountInitPlan {
            address: receipt_init.key,
            space: PAYMENT_RECEIPT_SPACE,
            discriminator: PAYMENT_RECEIPT_DISCRIMINATOR,
            seeds: PdaSeedSpec::Receipt {
                grant_pda: grant_acct.key,
                payment_id,
                bump: receipt_init.bump,
            },
            permanent_replay_lock: true,
        }),
        spl_transfer: Some(SplTransferCheckedPlan {
            token_program: mint.token_program,
            source: vault_token.key,
            mint: mint.key,
            destination: recipient_token.key,
            authority: policy_acct.key,
            amount,
            decimals: mint.decimals,
            policy_signer_seeds: Some(PdaSeedSpec::Policy {
                owner: policy.owner,
                policy_id: policy.policy_id,
                bump: policy.bump,
            }),
        }),
        event: ProtocolEvent::DirectPaid {
            policy: policy_acct.key,
            grant: grant_acct.key,
            receipt: receipt_init.key,
            agent,
            payment_id,
            recipient_token_account: recipient_token.key,
            amount,
        },
    })
}

/// IX-05 adapter: validates agent signer, policy/grant PDAs, vault balance sync, and session PDA.
#[allow(clippy::too_many_arguments)]
pub fn plan_reserve_session(
    state: &WorldState,
    program_id: Pubkey,
    agent_signer: SignerMeta,
    agent: Pubkey,
    policy_acct: ProgramAccountMeta,
    grant_acct: ProgramAccountMeta,
    session_init: InitAccountMeta,
    vault_token: TokenAccountMeta,
    session_id: SessionId,
    maximum: u64,
    expires_at: Timestamp,
    clock_unix_timestamp: Timestamp,
) -> Result<ExecutionPlan, AdapterError> {
    require_signer(agent_signer)?;
    let policy = state
        .policy
        .as_ref()
        .ok_or(AdapterError::Engine(Error::PolicyNotInitialized))?;
    validate_existing_pda(
        program_id,
        policy_acct,
        POLICY_DISCRIMINATOR,
        policy.bump,
        true,
    )?;
    let gk = crate::state::GrantKey {
        policy: policy.key(),
        agent,
    };
    let grant = state
        .find_grant(&gk)
        .ok_or(AdapterError::Engine(Error::GrantNotFound))?;
    validate_existing_pda(
        program_id,
        grant_acct,
        GRANT_DISCRIMINATOR,
        grant.bump,
        true,
    )?;
    validate_vault_account(state, vault_token, policy_acct.key, false)?;
    validate_init_pda(session_init)?;

    let next_state = reserve_session(
        state,
        agent_signer.key,
        agent,
        session_id,
        maximum,
        expires_at,
        clock_unix_timestamp,
        session_init.bump,
    )?;
    Ok(ExecutionPlan {
        next_state,
        account_init: Some(AccountInitPlan {
            address: session_init.key,
            space: SESSION_SPACE,
            discriminator: SESSION_DISCRIMINATOR,
            seeds: PdaSeedSpec::Session {
                grant_pda: grant_acct.key,
                session_id,
                bump: session_init.bump,
            },
            permanent_replay_lock: true,
        }),
        spl_transfer: None,
        event: ProtocolEvent::SessionReserved {
            policy: policy_acct.key,
            grant: grant_acct.key,
            session: session_init.key,
            agent,
            session_id,
            maximum,
            expires_at,
            now: clock_unix_timestamp,
        },
    })
}

/// IX-06 adapter: validates agent signer, policy/grant/session PDAs, vault ATA, and recipient ATA.
#[allow(clippy::too_many_arguments)]
pub fn plan_settle_session(
    state: &WorldState,
    program_id: Pubkey,
    agent_signer: SignerMeta,
    agent: Pubkey,
    policy_acct: ProgramAccountMeta,
    grant_acct: ProgramAccountMeta,
    session_acct: ProgramAccountMeta,
    mint: MintMeta,
    vault_token: TokenAccountMeta,
    recipient_token: TokenAccountMeta,
    session_id: SessionId,
    amount: u64,
    clock_unix_timestamp: Timestamp,
) -> Result<ExecutionPlan, AdapterError> {
    require_signer(agent_signer)?;
    let policy = state
        .policy
        .as_ref()
        .ok_or(AdapterError::Engine(Error::PolicyNotInitialized))?;
    validate_existing_pda(
        program_id,
        policy_acct,
        POLICY_DISCRIMINATOR,
        policy.bump,
        true,
    )?;
    let gk = crate::state::GrantKey {
        policy: policy.key(),
        agent,
    };
    let grant = state
        .find_grant(&gk)
        .ok_or(AdapterError::Engine(Error::GrantNotFound))?;
    validate_existing_pda(
        program_id,
        grant_acct,
        GRANT_DISCRIMINATOR,
        grant.bump,
        true,
    )?;
    let sk = crate::state::SessionKey {
        grant: gk,
        session_id,
    };
    let sess = state
        .find_session(&sk)
        .ok_or(AdapterError::Engine(Error::SessionNotFound))?;
    validate_existing_pda(
        program_id,
        session_acct,
        SESSION_DISCRIMINATOR,
        sess.bump,
        true,
    )?;
    validate_vault_account(state, vault_token, policy_acct.key, true)?;
    if recipient_token.key == vault_token.key {
        return Err(AdapterError::DuplicateMutableAccount);
    }
    if !recipient_token.is_writable {
        return Err(AdapterError::AccountNotWritable);
    }
    if recipient_token.mint != mint.key {
        return Err(AdapterError::WrongTokenAccountMint);
    }
    if recipient_token.token_program != mint.token_program {
        return Err(AdapterError::WrongTokenAccountProgram);
    }

    let tp = classify_token_program(mint.token_program);
    let next_state = settle_session(
        state,
        agent_signer.key,
        agent,
        session_id,
        mint.key,
        recipient_token.key,
        amount,
        clock_unix_timestamp,
        tp,
    )?;
    let released = sess.maximum.saturating_sub(amount);
    Ok(ExecutionPlan {
        next_state,
        account_init: None,
        spl_transfer: Some(SplTransferCheckedPlan {
            token_program: mint.token_program,
            source: vault_token.key,
            mint: mint.key,
            destination: recipient_token.key,
            authority: policy_acct.key,
            amount,
            decimals: mint.decimals,
            policy_signer_seeds: Some(PdaSeedSpec::Policy {
                owner: policy.owner,
                policy_id: policy.policy_id,
                bump: policy.bump,
            }),
        }),
        event: ProtocolEvent::SessionSettled {
            policy: policy_acct.key,
            grant: grant_acct.key,
            session: session_acct.key,
            agent,
            session_id,
            recipient_token_account: recipient_token.key,
            amount,
            released,
            now: clock_unix_timestamp,
        },
    })
}

/// IX-07 adapter: validates owner signer and policy/grant PDAs, revoking grant without touching sessions.
pub fn plan_revoke_agent(
    state: &WorldState,
    program_id: Pubkey,
    owner: SignerMeta,
    policy_acct: ProgramAccountMeta,
    grant_acct: ProgramAccountMeta,
    agent: Pubkey,
) -> Result<ExecutionPlan, AdapterError> {
    require_signer(owner)?;
    let policy = state
        .policy
        .as_ref()
        .ok_or(AdapterError::Engine(Error::PolicyNotInitialized))?;
    validate_existing_pda(
        program_id,
        policy_acct,
        POLICY_DISCRIMINATOR,
        policy.bump,
        false,
    )?;
    let gk = crate::state::GrantKey {
        policy: policy.key(),
        agent,
    };
    let grant = state
        .find_grant(&gk)
        .ok_or(AdapterError::Engine(Error::GrantNotFound))?;
    validate_existing_pda(
        program_id,
        grant_acct,
        GRANT_DISCRIMINATOR,
        grant.bump,
        true,
    )?;
    let next_state = revoke_agent(state, owner.key, agent)?;
    Ok(ExecutionPlan {
        next_state,
        account_init: None,
        spl_transfer: None,
        event: ProtocolEvent::AgentRevoked {
            policy: policy_acct.key,
            grant: grant_acct.key,
            owner: owner.key,
            agent,
        },
    })
}

/// IX-08 adapter: validates caller signer and policy/grant/session PDAs, closing session on-chain.
#[allow(clippy::too_many_arguments)]
pub fn plan_close_session(
    state: &WorldState,
    program_id: Pubkey,
    caller: SignerMeta,
    policy_acct: ProgramAccountMeta,
    grant_acct: ProgramAccountMeta,
    session_acct: ProgramAccountMeta,
    agent: Pubkey,
    session_id: SessionId,
    clock_unix_timestamp: Timestamp,
) -> Result<ExecutionPlan, AdapterError> {
    require_signer(caller)?;
    let policy = state
        .policy
        .as_ref()
        .ok_or(AdapterError::Engine(Error::PolicyNotInitialized))?;
    validate_existing_pda(
        program_id,
        policy_acct,
        POLICY_DISCRIMINATOR,
        policy.bump,
        true,
    )?;
    let gk = crate::state::GrantKey {
        policy: policy.key(),
        agent,
    };
    let grant = state
        .find_grant(&gk)
        .ok_or(AdapterError::Engine(Error::GrantNotFound))?;
    validate_existing_pda(
        program_id,
        grant_acct,
        GRANT_DISCRIMINATOR,
        grant.bump,
        true,
    )?;
    let sk = crate::state::SessionKey {
        grant: gk,
        session_id,
    };
    let sess = state
        .find_session(&sk)
        .ok_or(AdapterError::Engine(Error::SessionNotFound))?;
    validate_existing_pda(
        program_id,
        session_acct,
        SESSION_DISCRIMINATOR,
        sess.bump,
        true,
    )?;
    let next_state = close_session(state, caller.key, agent, session_id, clock_unix_timestamp)?;
    Ok(ExecutionPlan {
        next_state,
        account_init: None,
        spl_transfer: None,
        event: ProtocolEvent::SessionClosed {
            policy: policy_acct.key,
            grant: grant_acct.key,
            session: session_acct.key,
            caller: caller.key,
            session_id,
            released: sess.maximum,
            now: clock_unix_timestamp,
        },
    })
}

/// IX-09 adapter: validates owner signer, policy PDA, vault ATA, and owner destination token account.
#[allow(clippy::too_many_arguments)]
pub fn plan_withdraw_unreserved(
    state: &WorldState,
    program_id: Pubkey,
    owner: SignerMeta,
    policy_acct: ProgramAccountMeta,
    mint: MintMeta,
    vault_token: TokenAccountMeta,
    owner_token: TokenAccountMeta,
    amount: u64,
) -> Result<ExecutionPlan, AdapterError> {
    require_signer(owner)?;
    let policy = state
        .policy
        .as_ref()
        .ok_or(AdapterError::Engine(Error::PolicyNotInitialized))?;
    validate_existing_pda(
        program_id,
        policy_acct,
        POLICY_DISCRIMINATOR,
        policy.bump,
        false,
    )?;
    validate_vault_account(state, vault_token, policy_acct.key, true)?;
    if owner_token.key == vault_token.key {
        return Err(AdapterError::DuplicateMutableAccount);
    }
    if !owner_token.is_writable {
        return Err(AdapterError::AccountNotWritable);
    }
    if owner_token.owner != owner.key {
        return Err(AdapterError::WrongTokenAccountOwner);
    }
    if owner_token.mint != mint.key {
        return Err(AdapterError::WrongTokenAccountMint);
    }
    if owner_token.token_program != mint.token_program {
        return Err(AdapterError::WrongTokenAccountProgram);
    }
    let tp = classify_token_program(mint.token_program);
    let next_state = withdraw_unreserved(state, owner.key, mint.key, amount, tp)?;
    Ok(ExecutionPlan {
        event: ProtocolEvent::UnreservedWithdrawn {
            policy: policy_acct.key,
            owner: owner.key,
            mint: mint.key,
            amount,
            vault_balance: next_state.vault_balance,
        },
        next_state,
        account_init: None,
        spl_transfer: Some(SplTransferCheckedPlan {
            token_program: mint.token_program,
            source: vault_token.key,
            mint: mint.key,
            destination: owner_token.key,
            authority: policy_acct.key,
            amount,
            decimals: mint.decimals,
            policy_signer_seeds: Some(PdaSeedSpec::Policy {
                owner: policy.owner,
                policy_id: policy.policy_id,
                bump: policy.bump,
            }),
        }),
    })
}
