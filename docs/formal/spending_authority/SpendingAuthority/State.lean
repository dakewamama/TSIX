import SpendingAuthority.Errors

namespace SpendingAuthority

abbrev Pubkey := Nat
abbrev PolicyId := Nat
abbrev PaymentId := Nat
abbrev SessionId := Nat
abbrev Timestamp := Int

def U8_MAX : Nat := 255
def U64_MAX : Nat := 2 ^ 64 - 1
def POLICY_VERSION : Nat := 1

/-- Checked unsigned 64-bit addition returning arithmeticOverflow if the sum exceeds U64_MAX. -/
def checkedAdd (a b : Nat) : Except Error Nat :=
  let s := a + b
  if s <= U64_MAX then
    .ok s
  else
    .error .arithmeticOverflow

/-- Checked unsigned 64-bit subtraction returning arithmeticOverflow on underflow. -/
def checkedSub (a b : Nat) : Except Error Nat :=
  if b <= a then
    .ok (a - b)
  else
    .error .arithmeticOverflow

/-- Token program discriminator. Only legacy SPL Token is accepted by this protocol. -/
inductive TokenProgram where
  | legacySpl
  | token2022
  | other (id : Pubkey)
  deriving Repr, DecidableEq, BEq

/-- Lifecycle state of a spending session. Settled and Closed are terminal. -/
inductive SessionStatus where
  | Open
  | Settled
  | Closed
  deriving Repr, DecidableEq, BEq

/-- Canonical PDA seed tuple for Policy: ["policy", owner, policy_id]. -/
structure PolicyKey where
  owner : Pubkey
  policyId : PolicyId
  deriving Repr, DecidableEq, BEq

/-- Canonical PDA seed tuple for Grant: ["grant", policy, agent]. -/
structure GrantKey where
  policy : PolicyKey
  agent : Pubkey
  deriving Repr, DecidableEq, BEq

/-- Canonical PDA seed tuple for Session: ["session", grant, session_id]. -/
structure SessionKey where
  grant : GrantKey
  sessionId : SessionId
  deriving Repr, DecidableEq, BEq

/-- Canonical PDA seed tuple for PaymentReceipt: ["receipt", grant, payment_id]. -/
structure ReceiptKey where
  grant : GrantKey
  paymentId : PaymentId
  deriving Repr, DecidableEq, BEq

/-- Organization-level shared spending policy account. -/
structure Policy where
  owner : Pubkey
  policyId : PolicyId
  mint : Pubkey
  vault : Pubkey
  lifetimeLimit : Nat
  spent : Nat
  reserved : Nat
  version : Nat
  bump : Nat
  deriving Repr, DecidableEq, BEq

def Policy.key (p : Policy) : PolicyKey :=
  { owner := p.owner, policyId := p.policyId }

/-- Per-agent spending grant pinned to a single recipient token account. -/
structure Grant where
  policy : PolicyKey
  agent : Pubkey
  recipientTokenAccount : Pubkey
  lifetimeLimit : Nat
  spent : Nat
  reserved : Nat
  active : Bool
  bump : Nat
  deriving Repr, DecidableEq, BEq

def Grant.key (g : Grant) : GrantKey :=
  { policy := g.policy, agent := g.agent }

/-- Bounded spending session reserving up to maximum until expiresAt. -/
structure Session where
  grant : GrantKey
  sessionId : SessionId
  maximum : Nat
  settledAmount : Nat
  expiresAt : Timestamp
  status : SessionStatus
  bump : Nat
  deriving Repr, DecidableEq, BEq

def Session.key (sess : Session) : SessionKey :=
  { grant := sess.grant, sessionId := sess.sessionId }

/-- Permanent replay-protection receipt recorded for each direct payment. -/
structure PaymentReceipt where
  grant : GrantKey
  paymentId : PaymentId
  recipientTokenAccount : Pubkey
  amount : Nat
  bump : Nat
  deriving Repr, DecidableEq, BEq

def PaymentReceipt.key (r : PaymentReceipt) : ReceiptKey :=
  { grant := r.grant, paymentId := r.paymentId }

/-- Complete protocol world state for one spending policy and its vault balance.
    Finite maps are represented as lists with key uniqueness enforced in WellFormed. -/
structure WorldState where
  policy : Option Policy
  vaultBalance : Nat
  grants : List Grant
  sessions : List Session
  receipts : List PaymentReceipt
  deriving Repr, DecidableEq, BEq

def WorldState.empty : WorldState :=
  { policy := none
    vaultBalance := 0
    grants := []
    sessions := []
    receipts := [] }

def findGrant : List Grant -> GrantKey -> Option Grant
  | [], _ => none
  | g :: gs, k => if g.key == k then some g else findGrant gs k

def updateGrant : List Grant -> Grant -> List Grant
  | [], _ => []
  | g :: gs, updated =>
    if g.key == updated.key then
      updated :: gs
    else
      g :: updateGrant gs updated

def findSession : List Session -> SessionKey -> Option Session
  | [], _ => none
  | sess :: rest, k => if sess.key == k then some sess else findSession rest k

def updateSession : List Session -> Session -> List Session
  | [], _ => []
  | sess :: rest, updated =>
    if sess.key == updated.key then
      updated :: rest
    else
      sess :: updateSession rest updated

def findReceipt : List PaymentReceipt -> ReceiptKey -> Option PaymentReceipt
  | [], _ => none
  | r :: rs, k => if r.key == k then some r else findReceipt rs k

def sumGrantSpent (grants : List Grant) : Nat :=
  grants.foldl (fun acc g => acc + g.spent) 0

def sumGrantReserved (grants : List Grant) : Nat :=
  grants.foldl (fun acc g => acc + g.reserved) 0

def openSessionMaximum (gk : GrantKey) (sess : Session) : Nat :=
  if sess.grant == gk && sess.status == .Open then sess.maximum else 0

def sumOpenSessionsForGrant (gk : GrantKey) (sessions : List Session) : Nat :=
  sessions.foldl (fun acc sess => acc + openSessionMaximum gk sess) 0

end SpendingAuthority
