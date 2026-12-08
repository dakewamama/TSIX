import SpendingAuthority.Errors
import SpendingAuthority.State

namespace SpendingAuthority

/-- IX-01: Initialize the organization spending policy for a legacy SPL mint and vault. -/
def initializePolicy
    (s : WorldState)
    (owner : Pubkey)
    (policyId : PolicyId)
    (mint : Pubkey)
    (vault : Pubkey)
    (lifetimeLimit : Nat)
    (tokenProgram : TokenProgram)
    (bump : Nat) : Except Error WorldState := do
  if s.policy.isSome then
    .error .policyAlreadyInitialized
  if tokenProgram != .legacySpl then
    .error .unsupportedTokenProgram
  if policyId > U64_MAX then
    .error .invalidIdentifier
  if bump > U8_MAX then
    .error .invalidBump
  if lifetimeLimit == 0 || lifetimeLimit > U64_MAX then
    .error .invalidLimit
  let policy : Policy :=
    { owner := owner
      policyId := policyId
      mint := mint
      vault := vault
      lifetimeLimit := lifetimeLimit
      spent := 0
      reserved := 0
      version := POLICY_VERSION
      bump := bump }
  .ok { s with policy := some policy }

/-- IX-02: Owner deposits legacy SPL tokens into the policy vault. -/
def deposit
    (s : WorldState)
    (caller : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram) : Except Error WorldState := do
  let some policy := s.policy
    | .error .policyNotInitialized
  if caller != policy.owner then
    .error .unauthorized
  if tokenProgram != .legacySpl then
    .error .unsupportedTokenProgram
  if amount == 0 || amount > U64_MAX then
    .error .invalidAmount
  let newVaultBalance ← checkedAdd s.vaultBalance amount
  .ok { s with vaultBalance := newVaultBalance }

/-- IX-03: Owner creates an active spending grant for an agent pinned to a recipient token account. -/
def grantAgent
    (s : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (recipientTokenAccount : Pubkey)
    (recipientMint : Pubkey)
    (tokenProgram : TokenProgram)
    (grantLimit : Nat)
    (bump : Nat) : Except Error WorldState := do
  let some policy := s.policy
    | .error .policyNotInitialized
  if caller != policy.owner then
    .error .unauthorized
  if tokenProgram != .legacySpl then
    .error .unsupportedTokenProgram
  if recipientMint != policy.mint || recipientTokenAccount == policy.vault then
    .error .invalidRecipient
  if grantLimit == 0 || grantLimit > U64_MAX then
    .error .invalidLimit
  if bump > U8_MAX then
    .error .invalidBump
  let gk : GrantKey := { policy := policy.key, agent := agent }
  if (findGrant s.grants gk).isSome then
    .error .grantAlreadyExists
  let newGrant : Grant :=
    { policy := policy.key
      agent := agent
      recipientTokenAccount := recipientTokenAccount
      lifetimeLimit := grantLimit
      spent := 0
      reserved := 0
      active := true
      bump := bump }
  .ok { s with grants := newGrant :: s.grants }

/-- IX-04: Agent executes a direct payment to its pinned recipient with permanent replay protection.
    Checks grant.active before receipt uniqueness. -/
def directPay
    (s : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (paymentId : PaymentId)
    (recipientTokenAccount : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram)
    (receiptBump : Nat) : Except Error WorldState := do
  let some policy := s.policy
    | .error .policyNotInitialized
  if tokenProgram != .legacySpl then
    .error .unsupportedTokenProgram
  if caller != agent then
    .error .unauthorized
  let gk : GrantKey := { policy := policy.key, agent := agent }
  let some grant := findGrant s.grants gk
    | .error .grantNotFound
  if !grant.active then
    .error .grantInactive
  if recipientTokenAccount != grant.recipientTokenAccount then
    .error .invalidRecipient
  if paymentId > U64_MAX then
    .error .invalidIdentifier
  if receiptBump > U8_MAX then
    .error .invalidBump
  if amount == 0 || amount > U64_MAX then
    .error .invalidAmount
  let rk : ReceiptKey := { grant := gk, paymentId := paymentId }
  if (findReceipt s.receipts rk).isSome then
    .error .paymentIdAlreadyUsed
  let policyUsed ← checkedAdd policy.spent policy.reserved
  let orgRemaining ← checkedSub policy.lifetimeLimit policyUsed
  if amount > orgRemaining then
    .error .orgLimitExceeded
  let grantUsed ← checkedAdd grant.spent grant.reserved
  let grantRemaining ← checkedSub grant.lifetimeLimit grantUsed
  if amount > grantRemaining then
    .error .grantLimitExceeded
  let unreserved ← checkedSub s.vaultBalance policy.reserved
  if amount > unreserved then
    .error .insufficientUnreservedLiquidity
  let newPolicySpent ← checkedAdd policy.spent amount
  let newGrantSpent ← checkedAdd grant.spent amount
  let newVaultBalance ← checkedSub s.vaultBalance amount
  let updatedPolicy : Policy := { policy with spent := newPolicySpent }
  let updatedGrant : Grant := { grant with spent := newGrantSpent }
  let receipt : PaymentReceipt :=
    { grant := gk
      paymentId := paymentId
      recipientTokenAccount := grant.recipientTokenAccount
      amount := amount
      bump := receiptBump }
  .ok
    { s with
      policy := some updatedPolicy
      vaultBalance := newVaultBalance
      grants := updateGrant s.grants updatedGrant
      receipts := receipt :: s.receipts }

/-- IX-05: Agent opens a bounded spending session reserving maximum against org cap, grant cap,
    and unreserved vault liquidity. Checks grant.active before session id uniqueness and requires
    expiresAt > now. -/
def reserveSession
    (s : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (sessionId : SessionId)
    (maximum : Nat)
    (expiresAt : Timestamp)
    (now : Timestamp)
    (sessionBump : Nat) : Except Error WorldState := do
  let some policy := s.policy
    | .error .policyNotInitialized
  if caller != agent then
    .error .unauthorized
  let gk : GrantKey := { policy := policy.key, agent := agent }
  let some grant := findGrant s.grants gk
    | .error .grantNotFound
  if !grant.active then
    .error .grantInactive
  if sessionId > U64_MAX then
    .error .invalidIdentifier
  if sessionBump > U8_MAX then
    .error .invalidBump
  if maximum == 0 || maximum > U64_MAX then
    .error .invalidAmount
  if !(expiresAt > now) then
    .error .invalidExpiry
  let sk : SessionKey := { grant := gk, sessionId := sessionId }
  if (findSession s.sessions sk).isSome then
    .error .sessionIdAlreadyUsed
  let policyUsed ← checkedAdd policy.spent policy.reserved
  let orgRemaining ← checkedSub policy.lifetimeLimit policyUsed
  if maximum > orgRemaining then
    .error .orgLimitExceeded
  let grantUsed ← checkedAdd grant.spent grant.reserved
  let grantRemaining ← checkedSub grant.lifetimeLimit grantUsed
  if maximum > grantRemaining then
    .error .grantLimitExceeded
  let unreserved ← checkedSub s.vaultBalance policy.reserved
  if maximum > unreserved then
    .error .insufficientUnreservedLiquidity
  let newPolicyReserved ← checkedAdd policy.reserved maximum
  let newGrantReserved ← checkedAdd grant.reserved maximum
  let updatedPolicy : Policy := { policy with reserved := newPolicyReserved }
  let updatedGrant : Grant := { grant with reserved := newGrantReserved }
  let sess : Session :=
    { grant := gk
      sessionId := sessionId
      maximum := maximum
      settledAmount := 0
      expiresAt := expiresAt
      status := .Open
      bump := sessionBump }
  .ok
    { s with
      policy := some updatedPolicy
      grants := updateGrant s.grants updatedGrant
      sessions := sess :: s.sessions }

/-- IX-06: Agent settles an Open session strictly before expiresAt, transferring amount to the
    pinned recipient and releasing the full reservation. Allowed even after grant revocation. -/
def settleSession
    (s : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (sessionId : SessionId)
    (recipientTokenAccount : Pubkey)
    (amount : Nat)
    (now : Timestamp)
    (tokenProgram : TokenProgram) : Except Error WorldState := do
  let some policy := s.policy
    | .error .policyNotInitialized
  if tokenProgram != .legacySpl then
    .error .unsupportedTokenProgram
  if caller != agent then
    .error .unauthorized
  let gk : GrantKey := { policy := policy.key, agent := agent }
  let some grant := findGrant s.grants gk
    | .error .grantNotFound
  if recipientTokenAccount != grant.recipientTokenAccount then
    .error .invalidRecipient
  let sk : SessionKey := { grant := gk, sessionId := sessionId }
  let some sess := findSession s.sessions sk
    | .error .sessionNotFound
  if sess.status != .Open then
    .error .sessionNotOpen
  if !(now < sess.expiresAt) then
    .error .sessionExpired
  if amount == 0 || amount > U64_MAX then
    .error .invalidAmount
  if amount > sess.maximum then
    .error .exceedsSessionMaximum
  let newPolicyReserved ← checkedSub policy.reserved sess.maximum
  let newPolicySpent ← checkedAdd policy.spent amount
  let newGrantReserved ← checkedSub grant.reserved sess.maximum
  let newGrantSpent ← checkedAdd grant.spent amount
  let newVaultBalance ← checkedSub s.vaultBalance amount
  let updatedPolicy : Policy :=
    { policy with spent := newPolicySpent, reserved := newPolicyReserved }
  let updatedGrant : Grant :=
    { grant with spent := newGrantSpent, reserved := newGrantReserved }
  let updatedSession : Session :=
    { sess with settledAmount := amount, status := .Settled }
  .ok
    { s with
      policy := some updatedPolicy
      vaultBalance := newVaultBalance
      grants := updateGrant s.grants updatedGrant
      sessions := updateSession s.sessions updatedSession }

/-- IX-07: Owner revokes an agent grant without modifying existing open sessions or reservations.
    Idempotent on already revoked grants. -/
def revokeAgent
    (s : WorldState)
    (caller : Pubkey)
    (agent : Pubkey) : Except Error WorldState := do
  let some policy := s.policy
    | .error .policyNotInitialized
  if caller != policy.owner then
    .error .unauthorized
  let gk : GrantKey := { policy := policy.key, agent := agent }
  let some grant := findGrant s.grants gk
    | .error .grantNotFound
  let updatedGrant : Grant := { grant with active := false }
  .ok { s with grants := updateGrant s.grants updatedGrant }

/-- IX-08: Close an Open session and release its reservation. Owner may close at any time;
    any caller may close at or after expiresAt. Allowed even after grant revocation. -/
def closeSession
    (s : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (sessionId : SessionId)
    (now : Timestamp) : Except Error WorldState := do
  let some policy := s.policy
    | .error .policyNotInitialized
  let gk : GrantKey := { policy := policy.key, agent := agent }
  let some grant := findGrant s.grants gk
    | .error .grantNotFound
  let sk : SessionKey := { grant := gk, sessionId := sessionId }
  let some sess := findSession s.sessions sk
    | .error .sessionNotFound
  if sess.status != .Open then
    .error .sessionNotOpen
  if !(caller == policy.owner || now >= sess.expiresAt) then
    .error .unauthorized
  let newPolicyReserved ← checkedSub policy.reserved sess.maximum
  let newGrantReserved ← checkedSub grant.reserved sess.maximum
  let updatedPolicy : Policy := { policy with reserved := newPolicyReserved }
  let updatedGrant : Grant := { grant with reserved := newGrantReserved }
  let updatedSession : Session := { sess with status := .Closed }
  .ok
    { s with
      policy := some updatedPolicy
      grants := updateGrant s.grants updatedGrant
      sessions := updateSession s.sessions updatedSession }

/-- IX-09: Owner withdraws unreserved legacy SPL liquidity from the policy vault. -/
def withdrawUnreserved
    (s : WorldState)
    (caller : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram) : Except Error WorldState := do
  let some policy := s.policy
    | .error .policyNotInitialized
  if caller != policy.owner then
    .error .unauthorized
  if tokenProgram != .legacySpl then
    .error .unsupportedTokenProgram
  if amount == 0 || amount > U64_MAX then
    .error .invalidAmount
  let unreserved ← checkedSub s.vaultBalance policy.reserved
  if amount > unreserved then
    .error .insufficientUnreservedLiquidity
  let newVaultBalance ← checkedSub s.vaultBalance amount
  .ok { s with vaultBalance := newVaultBalance }

/-- ENV: External direct SPL transfer into the policy vault. Never alters policy limits. -/
def strayDeposit (s : WorldState) (amount : Nat) : Except Error WorldState := do
  let newVaultBalance ← checkedAdd s.vaultBalance amount
  .ok { s with vaultBalance := newVaultBalance }

/-- Complete transition set: all 9 protocol instructions plus adversarial stray_deposit. -/
inductive Instruction where
  | initializePolicy
      (owner : Pubkey)
      (policyId : PolicyId)
      (mint : Pubkey)
      (vault : Pubkey)
      (lifetimeLimit : Nat)
      (tokenProgram : TokenProgram)
      (bump : Nat)
  | deposit
      (caller : Pubkey)
      (amount : Nat)
      (tokenProgram : TokenProgram)
  | grantAgent
      (caller : Pubkey)
      (agent : Pubkey)
      (recipientTokenAccount : Pubkey)
      (recipientMint : Pubkey)
      (tokenProgram : TokenProgram)
      (grantLimit : Nat)
      (bump : Nat)
  | directPay
      (caller : Pubkey)
      (agent : Pubkey)
      (paymentId : PaymentId)
      (recipientTokenAccount : Pubkey)
      (amount : Nat)
      (tokenProgram : TokenProgram)
      (receiptBump : Nat)
  | reserveSession
      (caller : Pubkey)
      (agent : Pubkey)
      (sessionId : SessionId)
      (maximum : Nat)
      (expiresAt : Timestamp)
      (now : Timestamp)
      (sessionBump : Nat)
  | settleSession
      (caller : Pubkey)
      (agent : Pubkey)
      (sessionId : SessionId)
      (recipientTokenAccount : Pubkey)
      (amount : Nat)
      (now : Timestamp)
      (tokenProgram : TokenProgram)
  | revokeAgent
      (caller : Pubkey)
      (agent : Pubkey)
  | closeSession
      (caller : Pubkey)
      (agent : Pubkey)
      (sessionId : SessionId)
      (now : Timestamp)
  | withdrawUnreserved
      (caller : Pubkey)
      (amount : Nat)
      (tokenProgram : TokenProgram)
  | strayDeposit
      (amount : Nat)
  deriving Repr, DecidableEq, BEq

/-- Total single-step transition function over WorldState. -/
def step (s : WorldState) : Instruction -> Except Error WorldState
  | .initializePolicy owner policyId mint vault lifetimeLimit tokenProgram bump =>
      initializePolicy s owner policyId mint vault lifetimeLimit tokenProgram bump
  | .deposit caller amount tokenProgram =>
      deposit s caller amount tokenProgram
  | .grantAgent caller agent recipientTokenAccount recipientMint tokenProgram grantLimit bump =>
      grantAgent s caller agent recipientTokenAccount recipientMint tokenProgram grantLimit bump
  | .directPay caller agent paymentId recipientTokenAccount amount tokenProgram receiptBump =>
      directPay s caller agent paymentId recipientTokenAccount amount tokenProgram receiptBump
  | .reserveSession caller agent sessionId maximum expiresAt now sessionBump =>
      reserveSession s caller agent sessionId maximum expiresAt now sessionBump
  | .settleSession caller agent sessionId recipientTokenAccount amount now tokenProgram =>
      settleSession s caller agent sessionId recipientTokenAccount amount now tokenProgram
  | .revokeAgent caller agent =>
      revokeAgent s caller agent
  | .closeSession caller agent sessionId now =>
      closeSession s caller agent sessionId now
  | .withdrawUnreserved caller amount tokenProgram =>
      withdrawUnreserved s caller amount tokenProgram
  | .strayDeposit amount =>
      strayDeposit s amount

end SpendingAuthority
