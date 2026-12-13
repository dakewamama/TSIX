import SpendingAuthority.Errors
import SpendingAuthority.State

namespace SpendingAuthority

/-- IX-01: Initialize the organization spending policy for a legacy SPL mint and vault.
    Requires uninitialized empty state (policy = none, vaultBalance = 0, empty lists). -/
def initializePolicy
    (s : WorldState)
    (owner : Pubkey)
    (policyId : PolicyId)
    (mint : Pubkey)
    (vault : Pubkey)
    (lifetimeLimit : Nat)
    (tokenProgram : TokenProgram)
    (bump : Nat) : Except Error WorldState :=
  match s.policy with
  | some _ => .error .policyAlreadyInitialized
  | none =>
    if s.vaultBalance != 0 || !s.grants.isEmpty || !s.sessions.isEmpty || !s.receipts.isEmpty then
      .error .invalidInitialState
    else if tokenProgram != .legacySpl then
      .error .unsupportedTokenProgram
    else if policyId > U64_MAX then
      .error .invalidIdentifier
    else if bump > U8_MAX then
      .error .invalidBump
    else if lifetimeLimit == 0 || lifetimeLimit > U64_MAX then
      .error .invalidLimit
    else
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

/-- IX-02: Owner deposits legacy SPL tokens of the policy mint into the policy vault. -/
def deposit
    (s : WorldState)
    (caller : Pubkey)
    (mint : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram) : Except Error WorldState :=
  match s.policy with
  | none => .error .policyNotInitialized
  | some policy =>
    if caller != policy.owner then
      .error .unauthorized
    else if tokenProgram != .legacySpl then
      .error .unsupportedTokenProgram
    else if mint != policy.mint then
      .error .invalidMint
    else if amount == 0 || amount > U64_MAX then
      .error .invalidAmount
    else
      match checkedAdd s.vaultBalance amount with
      | .error e => .error e
      | .ok newVaultBalance =>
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
    (bump : Nat) : Except Error WorldState :=
  match s.policy with
  | none => .error .policyNotInitialized
  | some policy =>
    if caller != policy.owner then
      .error .unauthorized
    else if tokenProgram != .legacySpl then
      .error .unsupportedTokenProgram
    else if recipientMint != policy.mint then
      .error .invalidMint
    else if recipientTokenAccount == policy.vault then
      .error .invalidRecipient
    else if grantLimit == 0 || grantLimit > U64_MAX then
      .error .invalidLimit
    else if bump > U8_MAX then
      .error .invalidBump
    else
      let gk : GrantKey := { policy := policy.key, agent := agent }
      match findGrant s.grants gk with
      | some _ => .error .grantAlreadyExists
      | none =>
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
    (mint : Pubkey)
    (recipientTokenAccount : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram)
    (receiptBump : Nat) : Except Error WorldState :=
  match s.policy with
  | none => .error .policyNotInitialized
  | some policy =>
    if tokenProgram != .legacySpl then
      .error .unsupportedTokenProgram
    else if mint != policy.mint then
      .error .invalidMint
    else if caller != agent then
      .error .unauthorized
    else
      let gk : GrantKey := { policy := policy.key, agent := agent }
      match findGrant s.grants gk with
      | none => .error .grantNotFound
      | some grant =>
        if !grant.active then
          .error .grantInactive
        else if recipientTokenAccount != grant.recipientTokenAccount then
          .error .invalidRecipient
        else if paymentId > U64_MAX then
          .error .invalidIdentifier
        else if receiptBump > U8_MAX then
          .error .invalidBump
        else if amount == 0 || amount > U64_MAX then
          .error .invalidAmount
        else
          let rk : ReceiptKey := { grant := gk, paymentId := paymentId }
          match findReceipt s.receipts rk with
          | some _ => .error .paymentIdAlreadyUsed
          | none =>
            match checkedAdd policy.spent policy.reserved with
            | .error e => .error e
            | .ok policyUsed =>
              match checkedSub policy.lifetimeLimit policyUsed with
              | .error e => .error e
              | .ok orgRemaining =>
                if amount > orgRemaining then
                  .error .orgLimitExceeded
                else
                  match checkedAdd grant.spent grant.reserved with
                  | .error e => .error e
                  | .ok grantUsed =>
                    match checkedSub grant.lifetimeLimit grantUsed with
                    | .error e => .error e
                    | .ok grantRemaining =>
                      if amount > grantRemaining then
                        .error .grantLimitExceeded
                      else
                        match checkedSub s.vaultBalance policy.reserved with
                        | .error e => .error e
                        | .ok unreserved =>
                          if amount > unreserved then
                            .error .insufficientUnreservedLiquidity
                          else
                            match checkedAdd policy.spent amount with
                            | .error e => .error e
                            | .ok newPolicySpent =>
                              match checkedAdd grant.spent amount with
                              | .error e => .error e
                              | .ok newGrantSpent =>
                                match checkedSub s.vaultBalance amount with
                                | .error e => .error e
                                | .ok newVaultBalance =>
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
    (sessionBump : Nat) : Except Error WorldState :=
  match s.policy with
  | none => .error .policyNotInitialized
  | some policy =>
    if caller != agent then
      .error .unauthorized
    else
      let gk : GrantKey := { policy := policy.key, agent := agent }
      match findGrant s.grants gk with
      | none => .error .grantNotFound
      | some grant =>
        if !grant.active then
          .error .grantInactive
        else if sessionId > U64_MAX then
          .error .invalidIdentifier
        else if sessionBump > U8_MAX then
          .error .invalidBump
        else if maximum == 0 || maximum > U64_MAX then
          .error .invalidAmount
        else if !(expiresAt > now) then
          .error .invalidExpiry
        else
          let sk : SessionKey := { grant := gk, sessionId := sessionId }
          match findSession s.sessions sk with
          | some _ => .error .sessionIdAlreadyUsed
          | none =>
            match checkedAdd policy.spent policy.reserved with
            | .error e => .error e
            | .ok policyUsed =>
              match checkedSub policy.lifetimeLimit policyUsed with
              | .error e => .error e
              | .ok orgRemaining =>
                if maximum > orgRemaining then
                  .error .orgLimitExceeded
                else
                  match checkedAdd grant.spent grant.reserved with
                  | .error e => .error e
                  | .ok grantUsed =>
                    match checkedSub grant.lifetimeLimit grantUsed with
                    | .error e => .error e
                    | .ok grantRemaining =>
                      if maximum > grantRemaining then
                        .error .grantLimitExceeded
                      else
                        match checkedSub s.vaultBalance policy.reserved with
                        | .error e => .error e
                        | .ok unreserved =>
                          if maximum > unreserved then
                            .error .insufficientUnreservedLiquidity
                          else
                            match checkedAdd policy.reserved maximum with
                            | .error e => .error e
                            | .ok newPolicyReserved =>
                              match checkedAdd grant.reserved maximum with
                              | .error e => .error e
                              | .ok newGrantReserved =>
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
    (mint : Pubkey)
    (recipientTokenAccount : Pubkey)
    (amount : Nat)
    (now : Timestamp)
    (tokenProgram : TokenProgram) : Except Error WorldState :=
  match s.policy with
  | none => .error .policyNotInitialized
  | some policy =>
    if tokenProgram != .legacySpl then
      .error .unsupportedTokenProgram
    else if mint != policy.mint then
      .error .invalidMint
    else if caller != agent then
      .error .unauthorized
    else
      let gk : GrantKey := { policy := policy.key, agent := agent }
      match findGrant s.grants gk with
      | none => .error .grantNotFound
      | some grant =>
        if recipientTokenAccount != grant.recipientTokenAccount then
          .error .invalidRecipient
        else
          let sk : SessionKey := { grant := gk, sessionId := sessionId }
          match findSession s.sessions sk with
          | none => .error .sessionNotFound
          | some sess =>
            if sess.status != .Open then
              .error .sessionNotOpen
            else if !(now < sess.expiresAt) then
              .error .sessionExpired
            else if amount == 0 || amount > U64_MAX then
              .error .invalidAmount
            else if amount > sess.maximum then
              .error .exceedsSessionMaximum
            else
              match checkedSub policy.reserved sess.maximum with
              | .error e => .error e
              | .ok newPolicyReserved =>
                match checkedAdd policy.spent amount with
                | .error e => .error e
                | .ok newPolicySpent =>
                  match checkedSub grant.reserved sess.maximum with
                  | .error e => .error e
                  | .ok newGrantReserved =>
                    match checkedAdd grant.spent amount with
                    | .error e => .error e
                    | .ok newGrantSpent =>
                      match checkedSub s.vaultBalance amount with
                      | .error e => .error e
                      | .ok newVaultBalance =>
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
    (agent : Pubkey) : Except Error WorldState :=
  match s.policy with
  | none => .error .policyNotInitialized
  | some policy =>
    if caller != policy.owner then
      .error .unauthorized
    else
      let gk : GrantKey := { policy := policy.key, agent := agent }
      match findGrant s.grants gk with
      | none => .error .grantNotFound
      | some grant =>
        let updatedGrant : Grant := { grant with active := false }
        .ok { s with grants := updateGrant s.grants updatedGrant }

/-- IX-08: Close an Open session and release its reservation. Owner may close at any time;
    any caller may close at or after expiresAt. Allowed even after grant revocation. -/
def closeSession
    (s : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (sessionId : SessionId)
    (now : Timestamp) : Except Error WorldState :=
  match s.policy with
  | none => .error .policyNotInitialized
  | some policy =>
    let gk : GrantKey := { policy := policy.key, agent := agent }
    match findGrant s.grants gk with
    | none => .error .grantNotFound
    | some grant =>
      let sk : SessionKey := { grant := gk, sessionId := sessionId }
      match findSession s.sessions sk with
      | none => .error .sessionNotFound
      | some sess =>
        if sess.status != .Open then
          .error .sessionNotOpen
        else if !(caller == policy.owner || now >= sess.expiresAt) then
          .error .unauthorized
        else
          match checkedSub policy.reserved sess.maximum with
          | .error e => .error e
          | .ok newPolicyReserved =>
            match checkedSub grant.reserved sess.maximum with
            | .error e => .error e
            | .ok newGrantReserved =>
              let updatedPolicy : Policy := { policy with reserved := newPolicyReserved }
              let updatedGrant : Grant := { grant with reserved := newGrantReserved }
              let updatedSession : Session := { sess with status := .Closed }
              .ok
                { s with
                  policy := some updatedPolicy
                  grants := updateGrant s.grants updatedGrant
                  sessions := updateSession s.sessions updatedSession }

/-- IX-09: Owner withdraws unreserved legacy SPL liquidity of the policy mint from the vault. -/
def withdrawUnreserved
    (s : WorldState)
    (caller : Pubkey)
    (mint : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram) : Except Error WorldState :=
  match s.policy with
  | none => .error .policyNotInitialized
  | some policy =>
    if caller != policy.owner then
      .error .unauthorized
    else if tokenProgram != .legacySpl then
      .error .unsupportedTokenProgram
    else if mint != policy.mint then
      .error .invalidMint
    else if amount == 0 || amount > U64_MAX then
      .error .invalidAmount
    else
      match checkedSub s.vaultBalance policy.reserved with
      | .error e => .error e
      | .ok unreserved =>
        if amount > unreserved then
          .error .insufficientUnreservedLiquidity
        else
          match checkedSub s.vaultBalance amount with
          | .error e => .error e
          | .ok newVaultBalance =>
            .ok { s with vaultBalance := newVaultBalance }

/-- ENV: External direct SPL transfer into an initialized policy vault.
    Never alters policy limits, spent, reserved, or grants. -/
def strayDeposit (s : WorldState) (amount : Nat) : Except Error WorldState :=
  match s.policy with
  | none => .error .policyNotInitialized
  | some _ =>
    match checkedAdd s.vaultBalance amount with
    | .error e => .error e
    | .ok newVaultBalance =>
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
      (mint : Pubkey)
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
      (mint : Pubkey)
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
      (mint : Pubkey)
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
      (mint : Pubkey)
      (amount : Nat)
      (tokenProgram : TokenProgram)
  | strayDeposit
      (amount : Nat)
  deriving Repr, DecidableEq

/-- Total single-step transition function over WorldState. -/
def step (s : WorldState) : Instruction -> Except Error WorldState
  | .initializePolicy owner policyId mint vault lifetimeLimit tokenProgram bump =>
      initializePolicy s owner policyId mint vault lifetimeLimit tokenProgram bump
  | .deposit caller mint amount tokenProgram =>
      deposit s caller mint amount tokenProgram
  | .grantAgent caller agent recipientTokenAccount recipientMint tokenProgram grantLimit bump =>
      grantAgent s caller agent recipientTokenAccount recipientMint tokenProgram grantLimit bump
  | .directPay caller agent paymentId mint recipientTokenAccount amount tokenProgram receiptBump =>
      directPay s caller agent paymentId mint recipientTokenAccount amount tokenProgram receiptBump
  | .reserveSession caller agent sessionId maximum expiresAt now sessionBump =>
      reserveSession s caller agent sessionId maximum expiresAt now sessionBump
  | .settleSession caller agent sessionId mint recipientTokenAccount amount now tokenProgram =>
      settleSession s caller agent sessionId mint recipientTokenAccount amount now tokenProgram
  | .revokeAgent caller agent =>
      revokeAgent s caller agent
  | .closeSession caller agent sessionId now =>
      closeSession s caller agent sessionId now
  | .withdrawUnreserved caller mint amount tokenProgram =>
      withdrawUnreserved s caller mint amount tokenProgram
  | .strayDeposit amount =>
      strayDeposit s amount

/-- Multi-step execution of an instruction trace. -/
def execTrace (s : WorldState) : List Instruction -> Except Error WorldState
  | [] => .ok s
  | ix :: rest =>
    match step s ix with
    | .error e => .error e
    | .ok s' => execTrace s' rest

end SpendingAuthority
