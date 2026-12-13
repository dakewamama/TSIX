import SpendingAuthority.State

namespace SpendingAuthority

/-- Structural key uniqueness predicate over a list of records. -/
def KeysUnique {α β : Type} (keyOf : α -> β) : List α -> Prop
  | [] => True
  | x :: xs => (∀ y ∈ xs, keyOf y ≠ keyOf x) ∧ KeysUnique keyOf xs

/-- Field range bounds for an initialized Policy account. -/
def PolicyBounds (p : Policy) : Prop :=
  p.policyId <= U64_MAX ∧
  0 < p.lifetimeLimit ∧ p.lifetimeLimit <= U64_MAX ∧
  p.spent <= U64_MAX ∧
  p.reserved <= U64_MAX ∧
  p.version = POLICY_VERSION ∧
  p.bump <= U8_MAX

/-- Field range bounds for a Grant account. -/
def GrantBounds (g : Grant) : Prop :=
  0 < g.lifetimeLimit ∧ g.lifetimeLimit <= U64_MAX ∧
  g.spent <= U64_MAX ∧
  g.reserved <= U64_MAX ∧
  g.bump <= U8_MAX

/-- Field range bounds and status-dependent settlement discipline for a Session account. -/
def SessionBounds (sess : Session) : Prop :=
  sess.sessionId <= U64_MAX ∧
  0 < sess.maximum ∧ sess.maximum <= U64_MAX ∧
  sess.settledAmount <= U64_MAX ∧
  sess.bump <= U8_MAX ∧
  match sess.status with
  | .Open => sess.settledAmount = 0
  | .Closed => sess.settledAmount = 0
  | .Settled => 0 < sess.settledAmount ∧ sess.settledAmount <= sess.maximum

/-- Field range bounds for a PaymentReceipt account. -/
def ReceiptBounds (r : PaymentReceipt) : Prop :=
  r.paymentId <= U64_MAX ∧
  0 < r.amount ∧ r.amount <= U64_MAX ∧
  r.bump <= U8_MAX

/-- Invariant 1: Integer and byte bounds across vault balance and all four account types. -/
def inv_bounds (s : WorldState) (p : Policy) : Prop :=
  s.vaultBalance <= U64_MAX ∧
  PolicyBounds p ∧
  (∀ g ∈ s.grants, GrantBounds g) ∧
  (∀ sess ∈ s.sessions, SessionBounds sess) ∧
  (∀ r ∈ s.receipts, ReceiptBounds r)

/-- Invariant 2: PDA key uniqueness and cross-account referential integrity. -/
def inv_relational (s : WorldState) (p : Policy) : Prop :=
  KeysUnique Grant.key s.grants ∧
  (∀ g ∈ s.grants, g.policy = p.key ∧ g.recipientTokenAccount ≠ p.vault) ∧
  KeysUnique Session.key s.sessions ∧
  (∀ sess ∈ s.sessions, (findGrant s.grants sess.grant).isSome) ∧
  KeysUnique PaymentReceipt.key s.receipts ∧
  (∀ r ∈ s.receipts, (findGrant s.grants r.grant).isSome)

/-- Invariant 3: Organization lifetime cap. -/
def inv_org_cap (p : Policy) : Prop :=
  p.spent + p.reserved <= p.lifetimeLimit

/-- Invariant 4: Per-grant lifetime cap across all grants. -/
def inv_grant_cap (s : WorldState) : Prop :=
  ∀ g ∈ s.grants, g.spent + g.reserved <= g.lifetimeLimit

/-- Invariant 5: Accounting conservation across policy, grants, and open sessions. -/
def inv_conservation (s : WorldState) (p : Policy) : Prop :=
  sumGrantSpent s.grants = p.spent ∧
  sumGrantReserved s.grants = p.reserved ∧
  (∀ g ∈ s.grants, sumOpenSessionsForGrant g.key s.sessions = g.reserved)

/-- Invariant 6: Vault solvency relative to total active reservations. -/
def inv_solvency (s : WorldState) (p : Policy) : Prop :=
  p.reserved <= s.vaultBalance

/-- Bundled global invariants for an initialized world state. -/
structure InitializedWellFormed (s : WorldState) (p : Policy) : Prop where
  vault_le_u64 : s.vaultBalance <= U64_MAX
  policy_bounds : PolicyBounds p
  grants_bounds : ∀ g ∈ s.grants, GrantBounds g
  sessions_bounds : ∀ sess ∈ s.sessions, SessionBounds sess
  receipts_bounds : ∀ r ∈ s.receipts, ReceiptBounds r
  grants_unique : KeysUnique Grant.key s.grants
  grants_relational : ∀ g ∈ s.grants, g.policy = p.key ∧ g.recipientTokenAccount ≠ p.vault
  sessions_unique : KeysUnique Session.key s.sessions
  sessions_grant_exists : ∀ sess ∈ s.sessions, (findGrant s.grants sess.grant).isSome
  receipts_unique : KeysUnique PaymentReceipt.key s.receipts
  receipts_grant_exists : ∀ r ∈ s.receipts, (findGrant s.grants r.grant).isSome
  org_cap : p.spent + p.reserved <= p.lifetimeLimit
  grant_cap : ∀ g ∈ s.grants, g.spent + g.reserved <= g.lifetimeLimit
  conservation_spent : sumGrantSpent s.grants = p.spent
  conservation_reserved : sumGrantReserved s.grants = p.reserved
  conservation_sessions : ∀ g ∈ s.grants, sumOpenSessionsForGrant g.key s.sessions = g.reserved
  solvency : p.reserved <= s.vaultBalance

theorem InitializedWellFormed.to_inv_bounds {s : WorldState} {p : Policy}
    (wf : InitializedWellFormed s p) : inv_bounds s p :=
  ⟨wf.vault_le_u64, wf.policy_bounds, wf.grants_bounds, wf.sessions_bounds, wf.receipts_bounds⟩

theorem InitializedWellFormed.to_inv_relational {s : WorldState} {p : Policy}
    (wf : InitializedWellFormed s p) : inv_relational s p :=
  ⟨wf.grants_unique, wf.grants_relational, wf.sessions_unique, wf.sessions_grant_exists,
    wf.receipts_unique, wf.receipts_grant_exists⟩

theorem InitializedWellFormed.to_inv_org_cap {s : WorldState} {p : Policy}
    (wf : InitializedWellFormed s p) : inv_org_cap p :=
  wf.org_cap

theorem InitializedWellFormed.to_inv_grant_cap {s : WorldState} {p : Policy}
    (wf : InitializedWellFormed s p) : inv_grant_cap s :=
  wf.grant_cap

theorem InitializedWellFormed.to_inv_conservation {s : WorldState} {p : Policy}
    (wf : InitializedWellFormed s p) : inv_conservation s p :=
  ⟨wf.conservation_spent, wf.conservation_reserved, wf.conservation_sessions⟩

theorem InitializedWellFormed.to_inv_solvency {s : WorldState} {p : Policy}
    (wf : InitializedWellFormed s p) : inv_solvency s p :=
  wf.solvency

/-- Global well-formedness predicate over WorldState. -/
def WellFormed (s : WorldState) : Prop :=
  match s.policy with
  | none =>
      s.vaultBalance = 0 ∧
      s.grants = [] ∧
      s.sessions = [] ∧
      s.receipts = []
  | some p => InitializedWellFormed s p

end SpendingAuthority
