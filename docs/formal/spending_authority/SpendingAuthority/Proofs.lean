import SpendingAuthority.Errors
import SpendingAuthority.State
import SpendingAuthority.Transitions
import SpendingAuthority.Invariants

namespace SpendingAuthority

section Helpers

private theorem checkedAdd_eq_ok {a b c : Nat} (h : checkedAdd a b = .ok c) :
    c = a + b ∧ a + b <= U64_MAX := by
  unfold checkedAdd at h
  split at h
  · cases h
    exact ⟨rfl, by assumption⟩
  · cases h

private theorem checkedSub_eq_ok {a b c : Nat} (h : checkedSub a b = .ok c) :
    b <= a ∧ c = a - b := by
  unfold checkedSub at h
  split at h
  · cases h
    exact ⟨by assumption, rfl⟩
  · cases h

private theorem checkedAdd_of_le {a b : Nat} (h : a + b <= U64_MAX) :
    checkedAdd a b = .ok (a + b) := by
  unfold checkedAdd
  simp [h]

private theorem checkedSub_of_le {a b : Nat} (h : b <= a) :
    checkedSub a b = .ok (a - b) := by
  unfold checkedSub
  simp [h]

private theorem foldl_add_shift {α : Type} (f : α -> Nat) (xs : List α) (init : Nat) :
    xs.foldl (fun acc x => acc + f x) init =
      init + xs.foldl (fun acc x => acc + f x) 0 := by
  induction xs generalizing init with
  | nil => simp
  | cons x rest ih =>
      simp only [List.foldl_cons, Nat.zero_add]
      rw [ih (init + f x), ih (f x)]
      omega

private theorem sumGrantSpent_cons (g : Grant) (gs : List Grant) :
    sumGrantSpent (g :: gs) = g.spent + sumGrantSpent gs := by
  unfold sumGrantSpent
  simp only [List.foldl_cons, Nat.zero_add]
  exact foldl_add_shift Grant.spent gs g.spent

private theorem sumGrantReserved_cons (g : Grant) (gs : List Grant) :
    sumGrantReserved (g :: gs) = g.reserved + sumGrantReserved gs := by
  unfold sumGrantReserved
  simp only [List.foldl_cons, Nat.zero_add]
  exact foldl_add_shift Grant.reserved gs g.reserved

private theorem sumOpenSessionsForGrant_cons (gk : GrantKey) (sess : Session) (ss : List Session) :
    sumOpenSessionsForGrant gk (sess :: ss) =
      openSessionMaximum gk sess + sumOpenSessionsForGrant gk ss := by
  unfold sumOpenSessionsForGrant
  simp only [List.foldl_cons, Nat.zero_add]
  exact foldl_add_shift (openSessionMaximum gk) ss (openSessionMaximum gk sess)

private theorem grant_reserved_le_sum {g : Grant} {gs : List Grant} (hmem : g ∈ gs) :
    g.reserved <= sumGrantReserved gs := by
  induction gs with
  | nil => cases hmem
  | cons x rest ih =>
      rw [sumGrantReserved_cons]
      rcases List.mem_cons.mp hmem with rfl | hrest
      · omega
      · have hle := ih hrest
        omega

private theorem openSessionMaximum_le_sum {gk : GrantKey} {sess : Session} {ss : List Session}
    (hmem : sess ∈ ss) :
    openSessionMaximum gk sess <= sumOpenSessionsForGrant gk ss := by
  induction ss with
  | nil => cases hmem
  | cons x rest ih =>
      rw [sumOpenSessionsForGrant_cons]
      rcases List.mem_cons.mp hmem with rfl | hrest
      · omega
      · have hle := ih hrest
        omega

private theorem sumOpenSessionsForGrant_eq_zero_of_no_match
    (gk : GrantKey) (ss : List Session)
    (hno : ∀ sess ∈ ss, sess.grant ≠ gk) :
    sumOpenSessionsForGrant gk ss = 0 := by
  induction ss with
  | nil => rfl
  | cons x rest ih =>
      rw [sumOpenSessionsForGrant_cons]
      have hx : x.grant ≠ gk := hno x List.mem_cons_self
      have hrest : sumOpenSessionsForGrant gk rest = 0 :=
        ih (fun s hs => hno s (List.mem_cons_of_mem x hs))
      unfold openSessionMaximum
      have hbeq : (x.grant == gk) = false := beq_false_of_ne hx
      simp [hbeq, hrest]

private theorem findGrant_some_mem {gs : List Grant} {k : GrantKey} {g : Grant}
    (h : findGrant gs k = some g) : g ∈ gs ∧ g.key = k := by
  induction gs with
  | nil => cases h
  | cons x rest ih =>
      unfold findGrant at h
      by_cases hkx : x.key = k
      · have hbeq : (x.key == k) = true := beq_iff_eq.mpr hkx
        rw [hbeq] at h
        simp only [↓reduceIte] at h
        cases h
        exact ⟨List.mem_cons_self, hkx⟩
      · have hbeq : (x.key == k) = false := beq_false_of_ne hkx
        rw [hbeq] at h
        simp only [Bool.false_eq_true, ↓reduceIte] at h
        have ⟨hmem, hkey⟩ := ih h
        exact ⟨List.mem_cons_of_mem x hmem, hkey⟩

private theorem findGrant_none_not_mem {gs : List Grant} {k : GrantKey}
    (h : findGrant gs k = none) : ∀ g ∈ gs, g.key ≠ k := by
  induction gs with
  | nil => intro g hg; cases hg
  | cons x rest ih =>
      unfold findGrant at h
      by_cases hkx : x.key = k
      · have hbeq : (x.key == k) = true := beq_iff_eq.mpr hkx
        rw [hbeq] at h
        simp only [↓reduceIte] at h
        cases h
      · have hbeq : (x.key == k) = false := beq_false_of_ne hkx
        rw [hbeq] at h
        simp only [Bool.false_eq_true, ↓reduceIte] at h
        intro g hg
        rcases List.mem_cons.mp hg with rfl | hrest
        · exact hkx
        · exact ih h g hrest

private theorem findGrant_isSome_cons {x : Grant} {gs : List Grant} {k : GrantKey}
    (h : (findGrant gs k).isSome) : (findGrant (x :: gs) k).isSome := by
  unfold findGrant
  by_cases hkx : x.key = k
  · have hbeq : (x.key == k) = true := beq_iff_eq.mpr hkx
    simp [hbeq]
  · have hbeq : (x.key == k) = false := beq_false_of_ne hkx
    simp [hbeq, h]

private theorem updateGrant_mem {gs : List Grant} {u x : Grant}
    (huniq : KeysUnique Grant.key gs)
    (hmem : x ∈ updateGrant gs u) :
    x = u ∨ (x ∈ gs ∧ x.key ≠ u.key) := by
  induction gs with
  | nil => cases hmem
  | cons g rest ih =>
      rcases huniq with ⟨hhead, htail⟩
      unfold updateGrant at hmem
      by_cases hkg : g.key = u.key
      · have hbeq : (g.key == u.key) = true := beq_iff_eq.mpr hkg
        rw [hbeq] at hmem
        simp only [↓reduceIte] at hmem
        rcases List.mem_cons.mp hmem with rfl | hrest
        · exact Or.inl rfl
        · refine Or.inr ⟨List.mem_cons_of_mem g hrest, ?_⟩
          intro hxeq
          exact hhead x hrest (hxeq.trans hkg.symm)
      · have hbeq : (g.key == u.key) = false := beq_false_of_ne hkg
        rw [hbeq] at hmem
        simp only [Bool.false_eq_true, ↓reduceIte] at hmem
        rcases List.mem_cons.mp hmem with rfl | hrest
        · exact Or.inr ⟨List.mem_cons_self, hkg⟩
        · rcases ih htail hrest with rfl | ⟨hrmem, hrne⟩
          · exact Or.inl rfl
          · exact Or.inr ⟨List.mem_cons_of_mem g hrmem, hrne⟩

private theorem updateGrant_keys_unique {gs : List Grant} {u : Grant}
    (huniq : KeysUnique Grant.key gs) :
    KeysUnique Grant.key (updateGrant gs u) := by
  induction gs with
  | nil => trivial
  | cons g rest ih =>
      rcases huniq with ⟨hhead, htail⟩
      unfold updateGrant
      by_cases hkg : g.key = u.key
      · have hbeq : (g.key == u.key) = true := beq_iff_eq.mpr hkg
        rw [hbeq]
        simp only [↓reduceIte]
        refine ⟨?_, htail⟩
        intro y hy hyk
        exact hhead y hy (hyk.trans hkg.symm)
      · have hbeq : (g.key == u.key) = false := beq_false_of_ne hkg
        rw [hbeq]
        simp only [Bool.false_eq_true, ↓reduceIte]
        refine ⟨?_, ih htail⟩
        intro y hy
        rcases updateGrant_mem htail hy with rfl | ⟨hymem, _⟩
        · exact Ne.symm hkg
        · exact hhead y hymem

private theorem findGrant_updateGrant_isSome {gs : List Grant} {u : Grant} {k : GrantKey}
    (h : (findGrant gs k).isSome) :
    (findGrant (updateGrant gs u) k).isSome := by
  induction gs with
  | nil => cases h
  | cons g rest ih =>
      unfold findGrant at h
      unfold updateGrant
      by_cases hkg : g.key = u.key
      · have hbeq : (g.key == u.key) = true := beq_iff_eq.mpr hkg
        rw [hbeq]
        simp only [↓reduceIte]
        unfold findGrant
        by_cases hgk : g.key = k
        · have hu : (u.key == k) = true := beq_iff_eq.mpr (hkg.symm.trans hgk)
          simp [hu]
        · have hgbeq : (g.key == k) = false := beq_false_of_ne hgk
          have hubeq : (u.key == k) = false := beq_false_of_ne (fun heq => hgk (hkg.trans heq))
          rw [hgbeq] at h
          simp only [Bool.false_eq_true, ↓reduceIte] at h
          simp [hubeq, h]
      · have hbeq : (g.key == u.key) = false := beq_false_of_ne hkg
        rw [hbeq]
        simp only [Bool.false_eq_true, ↓reduceIte]
        unfold findGrant
        by_cases hgk : g.key = k
        · have hgbeq : (g.key == k) = true := beq_iff_eq.mpr hgk
          simp [hgbeq]
        · have hgbeq : (g.key == k) = false := beq_false_of_ne hgk
          rw [hgbeq] at h
          simp only [Bool.false_eq_true, ↓reduceIte] at h
          simp [hgbeq, ih h]

private theorem sumGrantSpent_updateGrant {gs : List Grant} {old u : Grant}
    (hfind : findGrant gs u.key = some old) :
    sumGrantSpent (updateGrant gs u) + old.spent = sumGrantSpent gs + u.spent := by
  induction gs with
  | nil => cases hfind
  | cons g rest ih =>
      unfold findGrant at hfind
      unfold updateGrant
      by_cases hkg : g.key = u.key
      · have hbeq : (g.key == u.key) = true := beq_iff_eq.mpr hkg
        rw [hbeq] at hfind ⊢
        simp only [↓reduceIte] at hfind ⊢
        cases hfind
        rw [sumGrantSpent_cons, sumGrantSpent_cons]
        omega
      · have hbeq : (g.key == u.key) = false := beq_false_of_ne hkg
        rw [hbeq] at hfind ⊢
        simp only [Bool.false_eq_true, ↓reduceIte] at hfind ⊢
        rw [sumGrantSpent_cons, sumGrantSpent_cons]
        have hrec := ih hfind
        omega

private theorem sumGrantReserved_updateGrant {gs : List Grant} {old u : Grant}
    (hfind : findGrant gs u.key = some old) :
    sumGrantReserved (updateGrant gs u) + old.reserved = sumGrantReserved gs + u.reserved := by
  induction gs with
  | nil => cases hfind
  | cons g rest ih =>
      unfold findGrant at hfind
      unfold updateGrant
      by_cases hkg : g.key = u.key
      · have hbeq : (g.key == u.key) = true := beq_iff_eq.mpr hkg
        rw [hbeq] at hfind ⊢
        simp only [↓reduceIte] at hfind ⊢
        cases hfind
        rw [sumGrantReserved_cons, sumGrantReserved_cons]
        omega
      · have hbeq : (g.key == u.key) = false := beq_false_of_ne hkg
        rw [hbeq] at hfind ⊢
        simp only [Bool.false_eq_true, ↓reduceIte] at hfind ⊢
        rw [sumGrantReserved_cons, sumGrantReserved_cons]
        have hrec := ih hfind
        omega

private theorem findSession_some_mem {ss : List Session} {k : SessionKey} {sess : Session}
    (h : findSession ss k = some sess) : sess ∈ ss ∧ sess.key = k := by
  induction ss with
  | nil => cases h
  | cons x rest ih =>
      unfold findSession at h
      by_cases hkx : x.key = k
      · have hbeq : (x.key == k) = true := beq_iff_eq.mpr hkx
        rw [hbeq] at h
        simp only [↓reduceIte] at h
        cases h
        exact ⟨List.mem_cons_self, hkx⟩
      · have hbeq : (x.key == k) = false := beq_false_of_ne hkx
        rw [hbeq] at h
        simp only [Bool.false_eq_true, ↓reduceIte] at h
        have ⟨hmem, hkey⟩ := ih h
        exact ⟨List.mem_cons_of_mem x hmem, hkey⟩

private theorem findSession_none_not_mem {ss : List Session} {k : SessionKey}
    (h : findSession ss k = none) : ∀ sess ∈ ss, sess.key ≠ k := by
  induction ss with
  | nil => intro s hs; cases hs
  | cons x rest ih =>
      unfold findSession at h
      by_cases hkx : x.key = k
      · have hbeq : (x.key == k) = true := beq_iff_eq.mpr hkx
        rw [hbeq] at h
        simp only [↓reduceIte] at h
        cases h
      · have hbeq : (x.key == k) = false := beq_false_of_ne hkx
        rw [hbeq] at h
        simp only [Bool.false_eq_true, ↓reduceIte] at h
        intro s hs
        rcases List.mem_cons.mp hs with rfl | hrest
        · exact hkx
        · exact ih h s hrest

private theorem updateSession_mem {ss : List Session} {u x : Session}
    (huniq : KeysUnique Session.key ss)
    (hmem : x ∈ updateSession ss u) :
    x = u ∨ (x ∈ ss ∧ x.key ≠ u.key) := by
  induction ss with
  | nil => cases hmem
  | cons s rest ih =>
      rcases huniq with ⟨hhead, htail⟩
      unfold updateSession at hmem
      by_cases hks : s.key = u.key
      · have hbeq : (s.key == u.key) = true := beq_iff_eq.mpr hks
        rw [hbeq] at hmem
        simp only [↓reduceIte] at hmem
        rcases List.mem_cons.mp hmem with rfl | hrest
        · exact Or.inl rfl
        · refine Or.inr ⟨List.mem_cons_of_mem s hrest, ?_⟩
          intro hxeq
          exact hhead x hrest (hxeq.trans hks.symm)
      · have hbeq : (s.key == u.key) = false := beq_false_of_ne hks
        rw [hbeq] at hmem
        simp only [Bool.false_eq_true, ↓reduceIte] at hmem
        rcases List.mem_cons.mp hmem with rfl | hrest
        · exact Or.inr ⟨List.mem_cons_self, hks⟩
        · rcases ih htail hrest with rfl | ⟨hrmem, hrne⟩
          · exact Or.inl rfl
          · exact Or.inr ⟨List.mem_cons_of_mem s hrmem, hrne⟩

private theorem updateSession_keys_unique {ss : List Session} {u : Session}
    (huniq : KeysUnique Session.key ss) :
    KeysUnique Session.key (updateSession ss u) := by
  induction ss with
  | nil => trivial
  | cons s rest ih =>
      rcases huniq with ⟨hhead, htail⟩
      unfold updateSession
      by_cases hks : s.key = u.key
      · have hbeq : (s.key == u.key) = true := beq_iff_eq.mpr hks
        rw [hbeq]
        simp only [↓reduceIte]
        refine ⟨?_, htail⟩
        intro y hy hyk
        exact hhead y hy (hyk.trans hks.symm)
      · have hbeq : (s.key == u.key) = false := beq_false_of_ne hks
        rw [hbeq]
        simp only [Bool.false_eq_true, ↓reduceIte]
        refine ⟨?_, ih htail⟩
        intro y hy
        rcases updateSession_mem htail hy with rfl | ⟨hymem, _⟩
        · exact Ne.symm hks
        · exact hhead y hymem

private theorem findSession_updateSession_ne {ss : List Session} {u : Session} {k : SessionKey}
    (hne : k ≠ u.key) :
    findSession (updateSession ss u) k = findSession ss k := by
  induction ss with
  | nil => rfl
  | cons s rest ih =>
      unfold updateSession
      by_cases hks : s.key = u.key
      · have hbeq : (s.key == u.key) = true := beq_iff_eq.mpr hks
        rw [hbeq]
        simp only [↓reduceIte]
        unfold findSession
        have hsk : (s.key == k) = false := beq_false_of_ne (fun heq => hne (heq.symm.trans hks))
        have huk : (u.key == k) = false := beq_false_of_ne (Ne.symm hne)
        simp [hsk, huk]
      · have hbeq : (s.key == u.key) = false := beq_false_of_ne hks
        rw [hbeq]
        simp only [Bool.false_eq_true, ↓reduceIte]
        unfold findSession
        by_cases hsk : s.key = k
        · have hsbeq : (s.key == k) = true := beq_iff_eq.mpr hsk
          simp [hsbeq]
        · have hsbeq : (s.key == k) = false := beq_false_of_ne hsk
          simp [hsbeq, ih]

private theorem sumOpenSessionsForGrant_updateSession {ss : List Session} {old u : Session}
    (gk : GrantKey) (hfind : findSession ss u.key = some old) :
    sumOpenSessionsForGrant gk (updateSession ss u) + openSessionMaximum gk old =
      sumOpenSessionsForGrant gk ss + openSessionMaximum gk u := by
  induction ss with
  | nil => cases hfind
  | cons s rest ih =>
      unfold findSession at hfind
      unfold updateSession
      by_cases hks : s.key = u.key
      · have hbeq : (s.key == u.key) = true := beq_iff_eq.mpr hks
        rw [hbeq] at hfind ⊢
        simp only [↓reduceIte] at hfind ⊢
        cases hfind
        rw [sumOpenSessionsForGrant_cons, sumOpenSessionsForGrant_cons]
        omega
      · have hbeq : (s.key == u.key) = false := beq_false_of_ne hks
        rw [hbeq] at hfind ⊢
        simp only [Bool.false_eq_true, ↓reduceIte] at hfind ⊢
        rw [sumOpenSessionsForGrant_cons, sumOpenSessionsForGrant_cons]
        have hrec := ih hfind
        omega

private theorem findReceipt_none_not_mem {rs : List PaymentReceipt} {k : ReceiptKey}
    (h : findReceipt rs k = none) : ∀ r ∈ rs, r.key ≠ k := by
  induction rs with
  | nil => intro r hr; cases hr
  | cons x rest ih =>
      unfold findReceipt at h
      by_cases hkx : x.key = k
      · have hbeq : (x.key == k) = true := beq_iff_eq.mpr hkx
        rw [hbeq] at h
        simp only [↓reduceIte] at h
        cases h
      · have hbeq : (x.key == k) = false := beq_false_of_ne hkx
        rw [hbeq] at h
        simp only [Bool.false_eq_true, ↓reduceIte] at h
        intro r hr
        rcases List.mem_cons.mp hr with rfl | hrest
        · exact hkx
        · exact ih h r hrest

end Helpers

/-- Theorem 1: The empty initial world state is WellFormed. -/
theorem initialState_wellFormed : WellFormed WorldState.empty := by
  simp [WellFormed, WorldState.empty]

/-- Theorem 2.1: IX-01 initializePolicy preserves WellFormed. -/
theorem initializePolicy_preserves_wellFormed
    (s s' : WorldState)
    (owner : Pubkey)
    (policyId : PolicyId)
    (mint : Pubkey)
    (vault : Pubkey)
    (lifetimeLimit : Nat)
    (tokenProgram : TokenProgram)
    (bump : Nat)
    (_hwf : WellFormed s)
    (hstep : initializePolicy s owner policyId mint vault lifetimeLimit tokenProgram bump = .ok s') :
    WellFormed s' := by
  unfold initializePolicy at hstep
  cases hpol : s.policy with
  | some p => rw [hpol] at hstep; cases hstep
  | none =>
      rw [hpol] at hstep
      dsimp only at hstep
      split at hstep
      · cases hstep
      · rename_i hinit
        split at hstep
        · cases hstep
        · split at hstep
          · cases hstep
          · rename_i hpid
            split at hstep
            · cases hstep
            · rename_i hbump
              split at hstep
              · cases hstep
              · rename_i hlim
                cases hstep
                have hvb : s.vaultBalance = 0 := by
                  cases hv : s.vaultBalance with
                  | zero => rfl
                  | succ n => simp [hv] at hinit
                have hgrants : s.grants = [] := by
                  cases hg : s.grants with
                  | nil => rfl
                  | cons x xs => simp [hg] at hinit
                have hsessions : s.sessions = [] := by
                  cases hs : s.sessions with
                  | nil => rfl
                  | cons x xs => simp [hs] at hinit
                have hreceipts : s.receipts = [] := by
                  cases hr : s.receipts with
                  | nil => rfl
                  | cons x xs => simp [hr] at hinit
                have hlim_bounds : 0 < lifetimeLimit ∧ lifetimeLimit <= U64_MAX := by
                  simp only [Bool.or_eq_true, beq_iff_eq, decide_eq_true_eq, not_or] at hlim
                  omega
                have hpid_le : policyId <= U64_MAX := Nat.le_of_not_lt hpid
                have hbump_le : bump <= U8_MAX := Nat.le_of_not_lt hbump
                dsimp only [WellFormed]
                refine
                  { vault_le_u64 := by dsimp only; rw [hvb]; exact Nat.zero_le U64_MAX
                    policy_bounds := ⟨hpid_le, hlim_bounds.1, hlim_bounds.2,
                      Nat.zero_le U64_MAX, Nat.zero_le U64_MAX, rfl, hbump_le⟩
                    grants_bounds := by dsimp only; rw [hgrants]; intro g hg; cases hg
                    sessions_bounds := by dsimp only; rw [hsessions]; intro sess hs; cases hs
                    receipts_bounds := by dsimp only; rw [hreceipts]; intro r hr; cases hr
                    grants_unique := by dsimp only; rw [hgrants]; trivial
                    grants_relational := by dsimp only; rw [hgrants]; intro g hg; cases hg
                    sessions_unique := by dsimp only; rw [hsessions]; trivial
                    sessions_grant_exists := by dsimp only; rw [hsessions]; intro sess hs; cases hs
                    receipts_unique := by dsimp only; rw [hreceipts]; trivial
                    receipts_grant_exists := by dsimp only; rw [hreceipts]; intro r hr; cases hr
                    org_cap := by dsimp only; omega
                    grant_cap := by dsimp only; rw [hgrants]; intro g hg; cases hg
                    conservation_spent := by dsimp only; rw [hgrants]; rfl
                    conservation_reserved := by dsimp only; rw [hgrants]; rfl
                    conservation_sessions := by dsimp only; rw [hgrants]; intro g hg; cases hg
                    solvency := by dsimp only; exact Nat.zero_le _ }

/-- Theorem 2.2: IX-02 deposit preserves WellFormed. -/
theorem deposit_preserves_wellFormed
    (s s' : WorldState)
    (caller : Pubkey)
    (mint : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram)
    (hwf : WellFormed s)
    (hstep : deposit s caller mint amount tokenProgram = .ok s') :
    WellFormed s' := by
  unfold deposit at hstep
  cases hpol : s.policy with
  | none => rw [hpol] at hstep; cases hstep
  | some p =>
      unfold WellFormed at hwf
      rw [hpol] at hwf hstep
      dsimp only at hstep
      split at hstep
      · cases hstep
      · split at hstep
        · cases hstep
        · split at hstep
          · cases hstep
          · split at hstep
            · cases hstep
            · cases hadd : checkedAdd s.vaultBalance amount with
              | error _ => rw [hadd] at hstep; cases hstep
              | ok newBal =>
                  rw [hadd] at hstep
                  cases hstep
                  have ⟨hbal_eq, hbal_le⟩ := checkedAdd_eq_ok hadd
                  dsimp only [WellFormed]
                  exact
                    { hwf with
                      vault_le_u64 := by dsimp only; omega
                      solvency := by
                        have hsolv := hwf.solvency
                        dsimp only
                        omega }

/-- Theorem 2.3: IX-03 grantAgent preserves WellFormed. -/
theorem grantAgent_preserves_wellFormed
    (s s' : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (recipientTokenAccount : Pubkey)
    (recipientMint : Pubkey)
    (tokenProgram : TokenProgram)
    (grantLimit : Nat)
    (bump : Nat)
    (hwf : WellFormed s)
    (hstep : grantAgent s caller agent recipientTokenAccount recipientMint tokenProgram grantLimit bump = .ok s') :
    WellFormed s' := by
  unfold grantAgent at hstep
  cases hpol : s.policy with
  | none => rw [hpol] at hstep; cases hstep
  | some p =>
      unfold WellFormed at hwf
      rw [hpol] at hwf hstep
      dsimp only at hstep
      split at hstep
      · cases hstep
      · split at hstep
        · cases hstep
        · split at hstep
          · cases hstep
          · split at hstep
            · cases hstep
            · rename_i hrecip
              split at hstep
              · cases hstep
              · rename_i hlim
                split at hstep
                · cases hstep
                · rename_i hbump
                  cases hfg : findGrant s.grants { policy := p.key, agent := agent } with
                  | some _ => rw [hfg] at hstep; cases hstep
                  | none =>
                      rw [hfg] at hstep
                      cases hstep
                      have hrecip_ne : recipientTokenAccount ≠ p.vault := by
                        simpa [beq_iff_eq] using hrecip
                      have hlim_bounds : 0 < grantLimit ∧ grantLimit <= U64_MAX := by
                        simp only [Bool.or_eq_true, beq_iff_eq, decide_eq_true_eq, not_or] at hlim
                        omega
                      have hbump_le : bump <= U8_MAX := by omega
                      have hnotmem := findGrant_none_not_mem hfg
                      dsimp only [WellFormed]
                      refine
                        { hwf with
                          grants_bounds := by
                            intro g hg
                            dsimp only at hg
                            rcases List.mem_cons.mp hg with rfl | hrest
                            · exact ⟨hlim_bounds.1, hlim_bounds.2,
                                Nat.zero_le U64_MAX, Nat.zero_le U64_MAX, hbump_le⟩
                            · exact hwf.grants_bounds g hrest
                          grants_unique := ⟨fun y hy => hnotmem y hy, hwf.grants_unique⟩
                          grants_relational := by
                            intro g hg
                            dsimp only at hg
                            rcases List.mem_cons.mp hg with rfl | hrest
                            · exact ⟨rfl, hrecip_ne⟩
                            · exact hwf.grants_relational g hrest
                          sessions_grant_exists := by
                            intro sess hs
                            exact findGrant_isSome_cons (hwf.sessions_grant_exists sess hs)
                          receipts_grant_exists := by
                            intro r hr
                            exact findGrant_isSome_cons (hwf.receipts_grant_exists r hr)
                          grant_cap := by
                            intro g hg
                            dsimp only at hg
                            rcases List.mem_cons.mp hg with rfl | hrest
                            · dsimp only; omega
                            · exact hwf.grant_cap g hrest
                          conservation_spent := by
                            dsimp only
                            rw [sumGrantSpent_cons]
                            have hs := hwf.conservation_spent
                            dsimp only
                            omega
                          conservation_reserved := by
                            dsimp only
                            rw [sumGrantReserved_cons]
                            have hr := hwf.conservation_reserved
                            dsimp only
                            omega
                          conservation_sessions := by
                            intro g hg
                            dsimp only at hg ⊢
                            rcases List.mem_cons.mp hg with rfl | hrest
                            · dsimp only [Grant.key]
                              apply sumOpenSessionsForGrant_eq_zero_of_no_match
                              intro sess hsess heq
                              have hex := hwf.sessions_grant_exists sess hsess
                              rw [heq] at hex
                              simp [hfg] at hex
                            · exact hwf.conservation_sessions g hrest }

/-- Theorem 2.4: IX-04 directPay preserves WellFormed. -/
theorem directPay_preserves_wellFormed
    (s s' : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (paymentId : PaymentId)
    (mint : Pubkey)
    (recipientTokenAccount : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram)
    (receiptBump : Nat)
    (hwf : WellFormed s)
    (hstep : directPay s caller agent paymentId mint recipientTokenAccount amount tokenProgram receiptBump = .ok s') :
    WellFormed s' := by
  unfold directPay at hstep
  cases hpol : s.policy with
  | none => rw [hpol] at hstep; cases hstep
  | some p =>
      unfold WellFormed at hwf
      rw [hpol] at hwf hstep
      dsimp only at hstep
      by_cases htp : (tokenProgram != .legacySpl) = true
      · rw [ite_eq_left htp] at hstep; cases hstep
      · rw [ite_eq_right htp] at hstep
        by_cases hmint : (mint != p.mint) = true
        · rw [ite_eq_left hmint] at hstep; cases hstep
        · rw [ite_eq_right hmint] at hstep
          by_cases hauth : (caller != agent) = true
          · rw [ite_eq_left hauth] at hstep; cases hstep
          · rw [ite_eq_right hauth] at hstep
            cases hfg : findGrant s.grants { policy := p.key, agent := agent } with
            | none => rw [hfg] at hstep; cases hstep
            | some g =>
                rw [hfg] at hstep
                dsimp only at hstep
                by_cases hact : (!g.active) = true
                · rw [ite_eq_left hact] at hstep; cases hstep
                · rw [ite_eq_right hact] at hstep
                  by_cases hrec : (recipientTokenAccount != g.recipientTokenAccount) = true
                  · rw [ite_eq_left hrec] at hstep; cases hstep
                  · rw [ite_eq_right hrec] at hstep
                    by_cases hpid : paymentId > U64_MAX
                    · rw [ite_eq_left hpid] at hstep; cases hstep
                    · rw [ite_eq_right hpid] at hstep
                      by_cases hrbump : receiptBump > U8_MAX
                      · rw [ite_eq_left hrbump] at hstep; cases hstep
                      · rw [ite_eq_right hrbump] at hstep
                        by_cases hamt : (amount == 0 || decide (amount > U64_MAX)) = true
                        · rw [ite_eq_left hamt] at hstep; cases hstep
                        · rw [ite_eq_right hamt] at hstep
                          cases hfr : findReceipt s.receipts
                              { grant := { policy := p.key, agent := agent }, paymentId := paymentId } with
                          | some _ => rw [hfr] at hstep; cases hstep
                          | none =>
                              rw [hfr] at hstep
                              dsimp only at hstep
                              cases hpu : checkedAdd p.spent p.reserved with
                              | error _ => rw [hpu] at hstep; cases hstep
                              | ok policyUsed =>
                                  rw [hpu] at hstep; dsimp only at hstep
                                  cases horg : checkedSub p.lifetimeLimit policyUsed with
                                  | error _ => rw [horg] at hstep; cases hstep
                                  | ok orgRem =>
                                      rw [horg] at hstep; dsimp only at hstep
                                      by_cases horg_le : amount > orgRem
                                      · rw [ite_eq_left horg_le] at hstep; cases hstep
                                      · rw [ite_eq_right horg_le] at hstep
                                        cases hgu : checkedAdd g.spent g.reserved with
                                        | error _ => rw [hgu] at hstep; cases hstep
                                        | ok grantUsed =>
                                            rw [hgu] at hstep; dsimp only at hstep
                                            cases hgrem : checkedSub g.lifetimeLimit grantUsed with
                                            | error _ => rw [hgrem] at hstep; cases hstep
                                            | ok grantRem =>
                                                rw [hgrem] at hstep; dsimp only at hstep
                                                by_cases hgrant_le : amount > grantRem
                                                · rw [ite_eq_left hgrant_le] at hstep; cases hstep
                                                · rw [ite_eq_right hgrant_le] at hstep
                                                  cases hunres : checkedSub s.vaultBalance p.reserved with
                                                  | error _ => rw [hunres] at hstep; cases hstep
                                                  | ok unreserved =>
                                                      rw [hunres] at hstep; dsimp only at hstep
                                                      by_cases hunres_le : amount > unreserved
                                                      · rw [ite_eq_left hunres_le] at hstep; cases hstep
                                                      · rw [ite_eq_right hunres_le] at hstep
                                                        cases hnps : checkedAdd p.spent amount with
                                                        | error _ => rw [hnps] at hstep; cases hstep
                                                        | ok newPSpent =>
                                                            rw [hnps] at hstep; dsimp only at hstep
                                                            cases hngs : checkedAdd g.spent amount with
                                                            | error _ => rw [hngs] at hstep; cases hstep
                                                            | ok newGSpent =>
                                                                rw [hngs] at hstep; dsimp only at hstep
                                                                cases hnvb : checkedSub s.vaultBalance amount with
                                                                | error _ => rw [hnvb] at hstep; cases hstep
                                                                | ok newVault =>
                                                                    rw [hnvb] at hstep
                                                                    cases hstep
                                                                    have ⟨hg_mem, hg_key⟩ := findGrant_some_mem hfg
                                                                    have hg_bounds := hwf.grants_bounds g hg_mem
                                                                    have hg_rel := hwf.grants_relational g hg_mem
                                                                    have hp_bounds := hwf.policy_bounds
                                                                    have ⟨hpu_eq, _⟩ := checkedAdd_eq_ok hpu
                                                                    have ⟨horg_sub, horg_eq⟩ := checkedSub_eq_ok horg
                                                                    have ⟨hgu_eq, _⟩ := checkedAdd_eq_ok hgu
                                                                    have ⟨hgrem_sub, hgrem_eq⟩ := checkedSub_eq_ok hgrem
                                                                    have ⟨hunres_sub, hunres_eq⟩ := checkedSub_eq_ok hunres
                                                                    have ⟨hnps_eq, hnps_le⟩ := checkedAdd_eq_ok hnps
                                                                    have ⟨hngs_eq, hngs_le⟩ := checkedAdd_eq_ok hngs
                                                                    have ⟨hnvb_sub, hnvb_eq⟩ := checkedSub_eq_ok hnvb
                                                                    have hamt_bounds : 0 < amount ∧ amount <= U64_MAX := by
                                                                      simp only [Bool.or_eq_true, beq_iff_eq,
                                                                        decide_eq_true_eq, not_or] at hamt
                                                                      omega
                                                                    have hpid_le : paymentId <= U64_MAX := Nat.le_of_not_lt hpid
                                                                    have hrbump_le : receiptBump <= U8_MAX := Nat.le_of_not_lt hrbump
                                                                    have hrec_notmem := findReceipt_none_not_mem hfr
                                                                    let updatedGrant : Grant := { g with spent := newGSpent }
                                                                    have hug_key : updatedGrant.key = g.key := rfl
                                                                    have hfg_ug : findGrant s.grants updatedGrant.key = some g := by
                                                                      rw [hug_key, hg_key]; exact hfg
                                                                    dsimp only [WellFormed]
                                                                    refine
                                                                      { vault_le_u64 := by
                                                                          have hv := hwf.vault_le_u64
                                                                          dsimp only
                                                                          omega
                                                                        policy_bounds :=
                                                                          ⟨hp_bounds.1, hp_bounds.2.1, hp_bounds.2.2.1,
                                                                           by dsimp only; omega, hp_bounds.2.2.2.2.1,
                                                                           hp_bounds.2.2.2.2.2.1, hp_bounds.2.2.2.2.2.2⟩
                                                                        grants_bounds := by
                                                                          intro g' hg'
                                                                          dsimp only at hg'
                                                                          rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                                                          · exact ⟨hg_bounds.1, hg_bounds.2.1,
                                                                              by dsimp only; omega,
                                                                              hg_bounds.2.2.2.1, hg_bounds.2.2.2.2⟩
                                                                          · exact hwf.grants_bounds g' hmem'
                                                                        sessions_bounds := hwf.sessions_bounds
                                                                        receipts_bounds := by
                                                                          intro r hr
                                                                          dsimp only at hr
                                                                          rcases List.mem_cons.mp hr with rfl | hrest
                                                                          · exact ⟨hpid_le, hamt_bounds.1, hamt_bounds.2, hrbump_le⟩
                                                                          · exact hwf.receipts_bounds r hrest
                                                                        grants_unique := updateGrant_keys_unique hwf.grants_unique
                                                                        grants_relational := by
                                                                          intro g' hg'
                                                                          dsimp only at hg'
                                                                          rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                                                          · exact ⟨hg_rel.1, hg_rel.2⟩
                                                                          · exact hwf.grants_relational g' hmem'
                                                                        sessions_unique := hwf.sessions_unique
                                                                        sessions_grant_exists := by
                                                                          intro sess hs
                                                                          exact findGrant_updateGrant_isSome
                                                                            (hwf.sessions_grant_exists sess hs)
                                                                        receipts_unique := ⟨fun y hy => hrec_notmem y hy, hwf.receipts_unique⟩
                                                                        receipts_grant_exists := by
                                                                          intro r hr
                                                                          dsimp only at hr ⊢
                                                                          rcases List.mem_cons.mp hr with rfl | hrest
                                                                          · apply findGrant_updateGrant_isSome
                                                                            simp [hfg]
                                                                          · exact findGrant_updateGrant_isSome
                                                                              (hwf.receipts_grant_exists r hrest)
                                                                        org_cap := by
                                                                          dsimp only
                                                                          omega
                                                                        grant_cap := by
                                                                          intro g' hg'
                                                                          dsimp only at hg'
                                                                          rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                                                          · dsimp only
                                                                            omega
                                                                          · exact hwf.grant_cap g' hmem'
                                                                        conservation_spent := by
                                                                          have hsum := sumGrantSpent_updateGrant hfg_ug
                                                                          have hcs := hwf.conservation_spent
                                                                          dsimp only [updatedGrant] at hsum
                                                                          dsimp only
                                                                          omega
                                                                        conservation_reserved := by
                                                                          have hsum := sumGrantReserved_updateGrant hfg_ug
                                                                          have hcr := hwf.conservation_reserved
                                                                          dsimp only [updatedGrant] at hsum
                                                                          dsimp only
                                                                          omega
                                                                        conservation_sessions := by
                                                                          intro g' hg'
                                                                          dsimp only at hg' ⊢
                                                                          rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                                                          · exact hwf.conservation_sessions g hg_mem
                                                                          · exact hwf.conservation_sessions g' hmem'
                                                                        solvency := by
                                                                          dsimp only
                                                                          omega }

/-- Theorem 2.5: IX-05 reserveSession preserves WellFormed. -/
theorem reserveSession_preserves_wellFormed
    (s s' : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (sessionId : SessionId)
    (maximum : Nat)
    (expiresAt : Timestamp)
    (now : Timestamp)
    (sessionBump : Nat)
    (hwf : WellFormed s)
    (hstep : reserveSession s caller agent sessionId maximum expiresAt now sessionBump = .ok s') :
    WellFormed s' := by
  unfold reserveSession at hstep
  cases hpol : s.policy with
  | none => rw [hpol] at hstep; cases hstep
  | some p =>
      unfold WellFormed at hwf
      rw [hpol] at hwf hstep
      dsimp only at hstep
      split at hstep
      · cases hstep
      · cases hfg : findGrant s.grants { policy := p.key, agent := agent } with
        | none => rw [hfg] at hstep; cases hstep
        | some g =>
            rw [hfg] at hstep
            dsimp only at hstep
            split at hstep
            · cases hstep
            · split at hstep
              · cases hstep
              · rename_i hsid
                split at hstep
                · cases hstep
                · rename_i hsbump
                  split at hstep
                  · cases hstep
                  · rename_i hmax
                    split at hstep
                    · cases hstep
                    · cases hfs : findSession s.sessions
                        { grant := { policy := p.key, agent := agent }, sessionId := sessionId } with
                      | some _ => rw [hfs] at hstep; cases hstep
                      | none =>
                          rw [hfs] at hstep
                          dsimp only at hstep
                          cases hpu : checkedAdd p.spent p.reserved with
                          | error _ => rw [hpu] at hstep; cases hstep
                          | ok policyUsed =>
                              rw [hpu] at hstep; dsimp only at hstep
                              cases horg : checkedSub p.lifetimeLimit policyUsed with
                              | error _ => rw [horg] at hstep; cases hstep
                              | ok orgRem =>
                                  rw [horg] at hstep; dsimp only at hstep
                                  split at hstep
                                  · cases hstep
                                  · rename_i horg_le
                                    cases hgu : checkedAdd g.spent g.reserved with
                                    | error _ => rw [hgu] at hstep; cases hstep
                                    | ok grantUsed =>
                                        rw [hgu] at hstep; dsimp only at hstep
                                        cases hgrem : checkedSub g.lifetimeLimit grantUsed with
                                        | error _ => rw [hgrem] at hstep; cases hstep
                                        | ok grantRem =>
                                            rw [hgrem] at hstep; dsimp only at hstep
                                            split at hstep
                                            · cases hstep
                                            · rename_i hgrant_le
                                              cases hunres : checkedSub s.vaultBalance p.reserved with
                                              | error _ => rw [hunres] at hstep; cases hstep
                                              | ok unreserved =>
                                                  rw [hunres] at hstep; dsimp only at hstep
                                                  split at hstep
                                                  · cases hstep
                                                  · rename_i hunres_le
                                                    cases hnpr : checkedAdd p.reserved maximum with
                                                    | error _ => rw [hnpr] at hstep; cases hstep
                                                    | ok newPRes =>
                                                        rw [hnpr] at hstep; dsimp only at hstep
                                                        cases hngr : checkedAdd g.reserved maximum with
                                                        | error _ => rw [hngr] at hstep; cases hstep
                                                        | ok newGRes =>
                                                            rw [hngr] at hstep
                                                            cases hstep
                                                            have ⟨hg_mem, hg_key⟩ := findGrant_some_mem hfg
                                                            have hg_bounds := hwf.grants_bounds g hg_mem
                                                            have hg_rel := hwf.grants_relational g hg_mem
                                                            have hp_bounds := hwf.policy_bounds
                                                            have ⟨hpu_eq, _⟩ := checkedAdd_eq_ok hpu
                                                            have ⟨horg_sub, horg_eq⟩ := checkedSub_eq_ok horg
                                                            have ⟨hgu_eq, _⟩ := checkedAdd_eq_ok hgu
                                                            have ⟨hgrem_sub, hgrem_eq⟩ := checkedSub_eq_ok hgrem
                                                            have ⟨hunres_sub, hunres_eq⟩ := checkedSub_eq_ok hunres
                                                            have ⟨hnpr_eq, hnpr_le⟩ := checkedAdd_eq_ok hnpr
                                                            have ⟨hngr_eq, hngr_le⟩ := checkedAdd_eq_ok hngr
                                                            have hmax_bounds : 0 < maximum ∧ maximum <= U64_MAX := by
                                                              simp only [Bool.or_eq_true, beq_iff_eq,
                                                                decide_eq_true_eq, not_or] at hmax
                                                              omega
                                                            have hsid_le : sessionId <= U64_MAX := Nat.le_of_not_lt hsid
                                                            have hsbump_le : sessionBump <= U8_MAX := Nat.le_of_not_lt hsbump
                                                            have hsess_notmem := findSession_none_not_mem hfs
                                                            let updatedGrant : Grant := { g with reserved := newGRes }
                                                            let newSess : Session :=
                                                              { grant := { policy := p.key, agent := agent }
                                                                sessionId := sessionId
                                                                maximum := maximum
                                                                settledAmount := 0
                                                                expiresAt := expiresAt
                                                                status := .Open
                                                                bump := sessionBump }
                                                            have hug_key : updatedGrant.key = g.key := rfl
                                                            have hfg_ug : findGrant s.grants updatedGrant.key = some g := by
                                                              rw [hug_key, hg_key]; exact hfg
                                                            dsimp only [WellFormed]
                                                            refine
                                                              { vault_le_u64 := hwf.vault_le_u64
                                                                policy_bounds :=
                                                                  ⟨hp_bounds.1, hp_bounds.2.1, hp_bounds.2.2.1,
                                                                   hp_bounds.2.2.2.1, by dsimp only; omega,
                                                                   hp_bounds.2.2.2.2.2.1, hp_bounds.2.2.2.2.2.2⟩
                                                                grants_bounds := by
                                                                  intro g' hg'
                                                                  dsimp only at hg'
                                                                  rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                                                  · exact ⟨hg_bounds.1, hg_bounds.2.1, hg_bounds.2.2.1,
                                                                      by dsimp only; omega, hg_bounds.2.2.2.2⟩
                                                                  · exact hwf.grants_bounds g' hmem'
                                                                sessions_bounds := by
                                                                  intro sess hs
                                                                  dsimp only at hs
                                                                  rcases List.mem_cons.mp hs with rfl | hrest
                                                                  · exact ⟨hsid_le, hmax_bounds.1, hmax_bounds.2,
                                                                      Nat.zero_le U64_MAX, hsbump_le, rfl⟩
                                                                  · exact hwf.sessions_bounds sess hrest
                                                                receipts_bounds := hwf.receipts_bounds
                                                                grants_unique := updateGrant_keys_unique hwf.grants_unique
                                                                grants_relational := by
                                                                  intro g' hg'
                                                                  dsimp only at hg'
                                                                  rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                                                  · exact ⟨hg_rel.1, hg_rel.2⟩
                                                                  · exact hwf.grants_relational g' hmem'
                                                                sessions_unique := ⟨fun y hy => hsess_notmem y hy, hwf.sessions_unique⟩
                                                                sessions_grant_exists := by
                                                                  intro sess hs
                                                                  dsimp only at hs ⊢
                                                                  rcases List.mem_cons.mp hs with rfl | hrest
                                                                  · apply findGrant_updateGrant_isSome
                                                                    simp [hfg]
                                                                  · exact findGrant_updateGrant_isSome
                                                                      (hwf.sessions_grant_exists sess hrest)
                                                                receipts_unique := hwf.receipts_unique
                                                                receipts_grant_exists := by
                                                                  intro r hr
                                                                  exact findGrant_updateGrant_isSome
                                                                    (hwf.receipts_grant_exists r hr)
                                                                org_cap := by
                                                                  dsimp only
                                                                  omega
                                                                grant_cap := by
                                                                  intro g' hg'
                                                                  dsimp only at hg'
                                                                  rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                                                  · dsimp only
                                                                    omega
                                                                  · exact hwf.grant_cap g' hmem'
                                                                conservation_spent := by
                                                                  have hsum := sumGrantSpent_updateGrant hfg_ug
                                                                  have hcs := hwf.conservation_spent
                                                                  dsimp only [updatedGrant] at hsum
                                                                  dsimp only
                                                                  omega
                                                                conservation_reserved := by
                                                                  have hsum := sumGrantReserved_updateGrant hfg_ug
                                                                  have hcr := hwf.conservation_reserved
                                                                  dsimp only [updatedGrant] at hsum
                                                                  dsimp only
                                                                  omega
                                                                conservation_sessions := by
                                                                  intro g' hg'
                                                                  dsimp only at hg' ⊢
                                                                  rw [sumOpenSessionsForGrant_cons]
                                                                  rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', hne'⟩
                                                                  · have hcs := hwf.conservation_sessions g hg_mem
                                                                    have hkey_eq : updatedGrant.key = { policy := p.key, agent := agent } := by
                                                                      rw [hug_key, hg_key]
                                                                    have hopen : openSessionMaximum updatedGrant.key newSess = maximum := by
                                                                      unfold openSessionMaximum
                                                                      simp [newSess, hkey_eq]
                                                                    change openSessionMaximum updatedGrant.key newSess +
                                                                      sumOpenSessionsForGrant updatedGrant.key s.sessions = updatedGrant.reserved
                                                                    rw [hopen, hug_key]
                                                                    dsimp only [updatedGrant]
                                                                    omega
                                                                  · have hcs := hwf.conservation_sessions g' hmem'
                                                                    have hne_gk : { policy := p.key, agent := agent } ≠ g'.key := by
                                                                      intro heq
                                                                      exact hne' (heq.symm.trans (hg_key.symm.trans hug_key.symm))
                                                                    have hopen : openSessionMaximum g'.key newSess = 0 := by
                                                                      unfold openSessionMaximum
                                                                      have hbeq : ({ policy := p.key, agent := agent } == g'.key) = false :=
                                                                        beq_false_of_ne hne_gk
                                                                      simp [newSess, hbeq]
                                                                    change openSessionMaximum g'.key newSess +
                                                                      sumOpenSessionsForGrant g'.key s.sessions = g'.reserved
                                                                    rw [hopen]
                                                                    omega
                                                                solvency := by
                                                                  dsimp only
                                                                  omega }

/-- Theorem 2.6: IX-06 settleSession preserves WellFormed. -/
theorem settleSession_preserves_wellFormed
    (s s' : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (sessionId : SessionId)
    (mint : Pubkey)
    (recipientTokenAccount : Pubkey)
    (amount : Nat)
    (now : Timestamp)
    (tokenProgram : TokenProgram)
    (hwf : WellFormed s)
    (hstep : settleSession s caller agent sessionId mint recipientTokenAccount amount now tokenProgram = .ok s') :
    WellFormed s' := by
  unfold settleSession at hstep
  cases hpol : s.policy with
  | none => rw [hpol] at hstep; cases hstep
  | some p =>
      unfold WellFormed at hwf
      rw [hpol] at hwf hstep
      dsimp only at hstep
      split at hstep
      · cases hstep
      · split at hstep
        · cases hstep
        · split at hstep
          · cases hstep
          · cases hfg : findGrant s.grants { policy := p.key, agent := agent } with
            | none => rw [hfg] at hstep; cases hstep
            | some g =>
                rw [hfg] at hstep
                dsimp only at hstep
                split at hstep
                · cases hstep
                · cases hfs : findSession s.sessions
                    { grant := { policy := p.key, agent := agent }, sessionId := sessionId } with
                  | none => rw [hfs] at hstep; cases hstep
                  | some sess =>
                      rw [hfs] at hstep
                      dsimp only at hstep
                      split at hstep
                      · cases hstep
                      · rename_i hopen
                        split at hstep
                        · cases hstep
                        · split at hstep
                          · cases hstep
                          · rename_i hamt
                            split at hstep
                            · cases hstep
                            · rename_i hle_max
                              cases hnpr : checkedSub p.reserved sess.maximum with
                              | error _ => rw [hnpr] at hstep; cases hstep
                              | ok newPRes =>
                                  rw [hnpr] at hstep; dsimp only at hstep
                                  cases hnps : checkedAdd p.spent amount with
                                  | error _ => rw [hnps] at hstep; cases hstep
                                  | ok newPSpent =>
                                      rw [hnps] at hstep; dsimp only at hstep
                                      cases hngr : checkedSub g.reserved sess.maximum with
                                      | error _ => rw [hngr] at hstep; cases hstep
                                      | ok newGRes =>
                                          rw [hngr] at hstep; dsimp only at hstep
                                          cases hngs : checkedAdd g.spent amount with
                                          | error _ => rw [hngs] at hstep; cases hstep
                                          | ok newGSpent =>
                                              rw [hngs] at hstep; dsimp only at hstep
                                              cases hnvb : checkedSub s.vaultBalance amount with
                                              | error _ => rw [hnvb] at hstep; cases hstep
                                              | ok newVault =>
                                                  rw [hnvb] at hstep
                                                  cases hstep
                                                  have ⟨hg_mem, hg_key⟩ := findGrant_some_mem hfg
                                                  have ⟨hs_mem, hs_key⟩ := findSession_some_mem hfs
                                                  have hg_bounds := hwf.grants_bounds g hg_mem
                                                  have hg_rel := hwf.grants_relational g hg_mem
                                                  have hs_bounds := hwf.sessions_bounds sess hs_mem
                                                  have hp_bounds := hwf.policy_bounds
                                                  have hs_open : sess.status = .Open := by
                                                    simpa [bne_iff_ne] using hopen
                                                  have hs_grant : sess.grant = g.key := by
                                                    have h1 : sess.grant = { policy := p.key, agent := agent } :=
                                                      congrArg SessionKey.grant hs_key
                                                    exact h1.trans hg_key.symm
                                                  have hamt_bounds : 0 < amount ∧ amount <= U64_MAX := by
                                                    simp only [Bool.or_eq_true, beq_iff_eq,
                                                      decide_eq_true_eq, not_or] at hamt
                                                    omega
                                                  have hamt_le_max : amount <= sess.maximum := by omega
                                                  have ⟨hnpr_sub, hnpr_eq⟩ := checkedSub_eq_ok hnpr
                                                  have ⟨hnps_eq, hnps_le⟩ := checkedAdd_eq_ok hnps
                                                  have ⟨hngr_sub, hngr_eq⟩ := checkedSub_eq_ok hngr
                                                  have ⟨hngs_eq, hngs_le⟩ := checkedAdd_eq_ok hngs
                                                  have ⟨hnvb_sub, hnvb_eq⟩ := checkedSub_eq_ok hnvb
                                                  let updatedGrant : Grant :=
                                                    { g with spent := newGSpent, reserved := newGRes }
                                                  let updatedSess : Session :=
                                                    { sess with settledAmount := amount, status := .Settled }
                                                  have hug_key : updatedGrant.key = g.key := rfl
                                                  have hfg_ug : findGrant s.grants updatedGrant.key = some g := by
                                                    rw [hug_key, hg_key]; exact hfg
                                                  have hus_key : updatedSess.key = sess.key := rfl
                                                  have hfs_us : findSession s.sessions updatedSess.key = some sess := by
                                                    rw [hus_key, hs_key]; exact hfs
                                                  dsimp only [WellFormed]
                                                  refine
                                                    { vault_le_u64 := by
                                                        have hv := hwf.vault_le_u64
                                                        dsimp only
                                                        omega
                                                      policy_bounds :=
                                                        ⟨hp_bounds.1, hp_bounds.2.1, hp_bounds.2.2.1,
                                                         by dsimp only; omega,
                                                         by have hpr := hp_bounds.2.2.2.2.1; dsimp only; omega,
                                                         hp_bounds.2.2.2.2.2.1, hp_bounds.2.2.2.2.2.2⟩
                                                      grants_bounds := by
                                                        intro g' hg'
                                                        dsimp only at hg'
                                                        rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                                        · exact ⟨hg_bounds.1, hg_bounds.2.1,
                                                            by dsimp only; omega,
                                                            by have hgr := hg_bounds.2.2.2.1; dsimp only; omega,
                                                            hg_bounds.2.2.2.2⟩
                                                        · exact hwf.grants_bounds g' hmem'
                                                      sessions_bounds := by
                                                        intro s' hs'
                                                        dsimp only at hs'
                                                        rcases updateSession_mem hwf.sessions_unique hs' with rfl | ⟨hmem', _⟩
                                                        · exact ⟨hs_bounds.1, hs_bounds.2.1, hs_bounds.2.2.1,
                                                            hamt_bounds.2, hs_bounds.2.2.2.2.1,
                                                            ⟨hamt_bounds.1, hamt_le_max⟩⟩
                                                        · exact hwf.sessions_bounds s' hmem'
                                                      receipts_bounds := hwf.receipts_bounds
                                                      grants_unique := updateGrant_keys_unique hwf.grants_unique
                                                      grants_relational := by
                                                        intro g' hg'
                                                        dsimp only at hg'
                                                        rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                                        · exact ⟨hg_rel.1, hg_rel.2⟩
                                                        · exact hwf.grants_relational g' hmem'
                                                      sessions_unique := updateSession_keys_unique hwf.sessions_unique
                                                      sessions_grant_exists := by
                                                        intro s' hs'
                                                        dsimp only at hs' ⊢
                                                        rcases updateSession_mem hwf.sessions_unique hs' with rfl | ⟨hmem', _⟩
                                                        · exact findGrant_updateGrant_isSome
                                                            (hwf.sessions_grant_exists sess hs_mem)
                                                        · exact findGrant_updateGrant_isSome
                                                            (hwf.sessions_grant_exists s' hmem')
                                                      receipts_unique := hwf.receipts_unique
                                                      receipts_grant_exists := by
                                                        intro r hr
                                                        exact findGrant_updateGrant_isSome
                                                          (hwf.receipts_grant_exists r hr)
                                                      org_cap := by
                                                        have hoc := hwf.org_cap
                                                        dsimp only
                                                        omega
                                                      grant_cap := by
                                                        intro g' hg'
                                                        dsimp only at hg'
                                                        rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                                        · have hgc := hwf.grant_cap g hg_mem
                                                          dsimp only
                                                          omega
                                                        · exact hwf.grant_cap g' hmem'
                                                      conservation_spent := by
                                                        have hsum := sumGrantSpent_updateGrant hfg_ug
                                                        have hcs := hwf.conservation_spent
                                                        dsimp only [updatedGrant] at hsum
                                                        dsimp only
                                                        omega
                                                      conservation_reserved := by
                                                        have hsum := sumGrantReserved_updateGrant hfg_ug
                                                        have hcr := hwf.conservation_reserved
                                                        dsimp only [updatedGrant] at hsum
                                                        dsimp only
                                                        omega
                                                      conservation_sessions := by
                                                        intro g' hg'
                                                        dsimp only at hg' ⊢
                                                        have hsum := sumOpenSessionsForGrant_updateSession g'.key hfs_us
                                                        have hnew_zero : openSessionMaximum g'.key updatedSess = 0 := by
                                                          unfold openSessionMaximum
                                                          simp [updatedSess]
                                                        rw [hnew_zero] at hsum
                                                        rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', hne'⟩
                                                        · have hcs := hwf.conservation_sessions g hg_mem
                                                          have hold_val : openSessionMaximum updatedGrant.key sess = sess.maximum := by
                                                            unfold openSessionMaximum
                                                            simp [hug_key, hs_grant, hs_open]
                                                          rw [hold_val] at hsum
                                                          change sumOpenSessionsForGrant updatedGrant.key (updateSession s.sessions updatedSess) =
                                                            updatedGrant.reserved
                                                          rw [hug_key] at hsum ⊢
                                                          dsimp only [updatedGrant]
                                                          omega
                                                        · have hcs := hwf.conservation_sessions g' hmem'
                                                          have hne_gk : sess.grant ≠ g'.key := by
                                                            intro heq
                                                            exact hne' (heq.symm.trans (hs_grant.trans hug_key.symm))
                                                          have hold_zero : openSessionMaximum g'.key sess = 0 := by
                                                            unfold openSessionMaximum
                                                            have hbeq : (sess.grant == g'.key) = false := beq_false_of_ne hne_gk
                                                            simp [hbeq]
                                                          rw [hold_zero] at hsum
                                                          change sumOpenSessionsForGrant g'.key (updateSession s.sessions updatedSess) =
                                                            g'.reserved
                                                          omega
                                                      solvency := by
                                                        have hsolv := hwf.solvency
                                                        dsimp only
                                                        omega }

/-- Theorem 2.7: IX-07 revokeAgent preserves WellFormed. -/
theorem revokeAgent_preserves_wellFormed
    (s s' : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (hwf : WellFormed s)
    (hstep : revokeAgent s caller agent = .ok s') :
    WellFormed s' := by
  unfold revokeAgent at hstep
  cases hpol : s.policy with
  | none => rw [hpol] at hstep; cases hstep
  | some p =>
      unfold WellFormed at hwf
      rw [hpol] at hwf hstep
      dsimp only at hstep
      split at hstep
      · cases hstep
      · cases hfg : findGrant s.grants { policy := p.key, agent := agent } with
        | none => rw [hfg] at hstep; cases hstep
        | some g =>
            rw [hfg] at hstep
            cases hstep
            have ⟨hg_mem, hg_key⟩ := findGrant_some_mem hfg
            let updatedGrant : Grant := { g with active := false }
            have hug_key : updatedGrant.key = g.key := rfl
            have hfg_ug : findGrant s.grants updatedGrant.key = some g := by
              rw [hug_key, hg_key]; exact hfg
            dsimp only [WellFormed]
            refine
              { hwf with
                grants_bounds := by
                  intro g' hg'
                  dsimp only at hg'
                  rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                  · exact hwf.grants_bounds g hg_mem
                  · exact hwf.grants_bounds g' hmem'
                grants_unique := updateGrant_keys_unique hwf.grants_unique
                grants_relational := by
                  intro g' hg'
                  dsimp only at hg'
                  rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                  · exact hwf.grants_relational g hg_mem
                  · exact hwf.grants_relational g' hmem'
                sessions_grant_exists := by
                  intro sess hs
                  exact findGrant_updateGrant_isSome (hwf.sessions_grant_exists sess hs)
                receipts_grant_exists := by
                  intro r hr
                  exact findGrant_updateGrant_isSome (hwf.receipts_grant_exists r hr)
                grant_cap := by
                  intro g' hg'
                  dsimp only at hg'
                  rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                  · exact hwf.grant_cap g hg_mem
                  · exact hwf.grant_cap g' hmem'
                conservation_spent := by
                  have hsum := sumGrantSpent_updateGrant hfg_ug
                  have hcs := hwf.conservation_spent
                  dsimp only [updatedGrant] at hsum
                  dsimp only
                  omega
                conservation_reserved := by
                  have hsum := sumGrantReserved_updateGrant hfg_ug
                  have hcr := hwf.conservation_reserved
                  dsimp only [updatedGrant] at hsum
                  dsimp only
                  omega
                conservation_sessions := by
                  intro g' hg'
                  dsimp only at hg' ⊢
                  rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                  · exact hwf.conservation_sessions g hg_mem
                  · exact hwf.conservation_sessions g' hmem' }

/-- Theorem 2.8: IX-08 closeSession preserves WellFormed. -/
theorem closeSession_preserves_wellFormed
    (s s' : WorldState)
    (caller : Pubkey)
    (agent : Pubkey)
    (sessionId : SessionId)
    (now : Timestamp)
    (hwf : WellFormed s)
    (hstep : closeSession s caller agent sessionId now = .ok s') :
    WellFormed s' := by
  unfold closeSession at hstep
  cases hpol : s.policy with
  | none => rw [hpol] at hstep; cases hstep
  | some p =>
      unfold WellFormed at hwf
      rw [hpol] at hwf hstep
      dsimp only at hstep
      cases hfg : findGrant s.grants { policy := p.key, agent := agent } with
      | none => rw [hfg] at hstep; cases hstep
      | some g =>
          rw [hfg] at hstep
          dsimp only at hstep
          cases hfs : findSession s.sessions
              { grant := { policy := p.key, agent := agent }, sessionId := sessionId } with
          | none => rw [hfs] at hstep; cases hstep
          | some sess =>
              rw [hfs] at hstep
              dsimp only at hstep
              split at hstep
              · cases hstep
              · rename_i hopen
                split at hstep
                · cases hstep
                · cases hnpr : checkedSub p.reserved sess.maximum with
                  | error _ => rw [hnpr] at hstep; cases hstep
                  | ok newPRes =>
                      rw [hnpr] at hstep; dsimp only at hstep
                      cases hngr : checkedSub g.reserved sess.maximum with
                      | error _ => rw [hngr] at hstep; cases hstep
                      | ok newGRes =>
                          rw [hngr] at hstep
                          cases hstep
                          have ⟨hg_mem, hg_key⟩ := findGrant_some_mem hfg
                          have ⟨hs_mem, hs_key⟩ := findSession_some_mem hfs
                          have hg_bounds := hwf.grants_bounds g hg_mem
                          have hg_rel := hwf.grants_relational g hg_mem
                          have hs_bounds := hwf.sessions_bounds sess hs_mem
                          have hp_bounds := hwf.policy_bounds
                          have hs_open : sess.status = .Open := by
                            simpa [bne_iff_ne] using hopen
                          have hs_settled_zero : sess.settledAmount = 0 := by
                            have hsb := hs_bounds.2.2.2.2.2
                            rw [hs_open] at hsb
                            exact hsb
                          have hs_grant : sess.grant = g.key := by
                            have h1 : sess.grant = { policy := p.key, agent := agent } :=
                              congrArg SessionKey.grant hs_key
                            exact h1.trans hg_key.symm
                          have ⟨hnpr_sub, hnpr_eq⟩ := checkedSub_eq_ok hnpr
                          have ⟨hngr_sub, hngr_eq⟩ := checkedSub_eq_ok hngr
                          let updatedGrant : Grant := { g with reserved := newGRes }
                          let updatedSess : Session := { sess with status := .Closed }
                          have hug_key : updatedGrant.key = g.key := rfl
                          have hfg_ug : findGrant s.grants updatedGrant.key = some g := by
                            rw [hug_key, hg_key]; exact hfg
                          have hus_key : updatedSess.key = sess.key := rfl
                          have hfs_us : findSession s.sessions updatedSess.key = some sess := by
                            rw [hus_key, hs_key]; exact hfs
                          dsimp only [WellFormed]
                          refine
                            { vault_le_u64 := hwf.vault_le_u64
                              policy_bounds :=
                                ⟨hp_bounds.1, hp_bounds.2.1, hp_bounds.2.2.1,
                                 hp_bounds.2.2.2.1,
                                 by have hpr := hp_bounds.2.2.2.2.1; dsimp only; omega,
                                 hp_bounds.2.2.2.2.2.1, hp_bounds.2.2.2.2.2.2⟩
                              grants_bounds := by
                                intro g' hg'
                                dsimp only at hg'
                                rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                · exact ⟨hg_bounds.1, hg_bounds.2.1, hg_bounds.2.2.1,
                                    by have hgr := hg_bounds.2.2.2.1; dsimp only; omega,
                                    hg_bounds.2.2.2.2⟩
                                · exact hwf.grants_bounds g' hmem'
                              sessions_bounds := by
                                intro s' hs'
                                dsimp only at hs'
                                rcases updateSession_mem hwf.sessions_unique hs' with rfl | ⟨hmem', _⟩
                                · exact ⟨hs_bounds.1, hs_bounds.2.1, hs_bounds.2.2.1,
                                    hs_bounds.2.2.2.1, hs_bounds.2.2.2.2.1, hs_settled_zero⟩
                                · exact hwf.sessions_bounds s' hmem'
                              receipts_bounds := hwf.receipts_bounds
                              grants_unique := updateGrant_keys_unique hwf.grants_unique
                              grants_relational := by
                                intro g' hg'
                                dsimp only at hg'
                                rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                · exact ⟨hg_rel.1, hg_rel.2⟩
                                · exact hwf.grants_relational g' hmem'
                              sessions_unique := updateSession_keys_unique hwf.sessions_unique
                              sessions_grant_exists := by
                                intro s' hs'
                                dsimp only at hs' ⊢
                                rcases updateSession_mem hwf.sessions_unique hs' with rfl | ⟨hmem', _⟩
                                · exact findGrant_updateGrant_isSome
                                    (hwf.sessions_grant_exists sess hs_mem)
                                · exact findGrant_updateGrant_isSome
                                    (hwf.sessions_grant_exists s' hmem')
                              receipts_unique := hwf.receipts_unique
                              receipts_grant_exists := by
                                intro r hr
                                exact findGrant_updateGrant_isSome
                                  (hwf.receipts_grant_exists r hr)
                              org_cap := by
                                have hoc := hwf.org_cap
                                dsimp only
                                omega
                              grant_cap := by
                                intro g' hg'
                                dsimp only at hg'
                                rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', _⟩
                                · have hgc := hwf.grant_cap g hg_mem
                                  dsimp only
                                  omega
                                · exact hwf.grant_cap g' hmem'
                              conservation_spent := by
                                have hsum := sumGrantSpent_updateGrant hfg_ug
                                have hcs := hwf.conservation_spent
                                dsimp only [updatedGrant] at hsum
                                dsimp only
                                omega
                              conservation_reserved := by
                                have hsum := sumGrantReserved_updateGrant hfg_ug
                                have hcr := hwf.conservation_reserved
                                dsimp only [updatedGrant] at hsum
                                dsimp only
                                omega
                              conservation_sessions := by
                                intro g' hg'
                                dsimp only at hg' ⊢
                                have hsum := sumOpenSessionsForGrant_updateSession g'.key hfs_us
                                have hnew_zero : openSessionMaximum g'.key updatedSess = 0 := by
                                  unfold openSessionMaximum
                                  simp [updatedSess]
                                rw [hnew_zero] at hsum
                                rcases updateGrant_mem hwf.grants_unique hg' with rfl | ⟨hmem', hne'⟩
                                · have hcs := hwf.conservation_sessions g hg_mem
                                  have hold_val : openSessionMaximum updatedGrant.key sess = sess.maximum := by
                                    unfold openSessionMaximum
                                    simp [hug_key, hs_grant, hs_open]
                                  rw [hold_val] at hsum
                                  change sumOpenSessionsForGrant updatedGrant.key (updateSession s.sessions updatedSess) =
                                    updatedGrant.reserved
                                  rw [hug_key] at hsum ⊢
                                  dsimp only [updatedGrant]
                                  omega
                                · have hcs := hwf.conservation_sessions g' hmem'
                                  have hne_gk : sess.grant ≠ g'.key := by
                                    intro heq
                                    exact hne' (heq.symm.trans (hs_grant.trans hug_key.symm))
                                  have hold_zero : openSessionMaximum g'.key sess = 0 := by
                                    unfold openSessionMaximum
                                    have hbeq : (sess.grant == g'.key) = false := beq_false_of_ne hne_gk
                                    simp [hbeq]
                                  rw [hold_zero] at hsum
                                  change sumOpenSessionsForGrant g'.key (updateSession s.sessions updatedSess) =
                                    g'.reserved
                                  omega
                              solvency := by
                                have hsolv := hwf.solvency
                                dsimp only
                                omega }

/-- Theorem 2.9: IX-09 withdrawUnreserved preserves WellFormed. -/
theorem withdrawUnreserved_preserves_wellFormed
    (s s' : WorldState)
    (caller : Pubkey)
    (mint : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram)
    (hwf : WellFormed s)
    (hstep : withdrawUnreserved s caller mint amount tokenProgram = .ok s') :
    WellFormed s' := by
  unfold withdrawUnreserved at hstep
  cases hpol : s.policy with
  | none => rw [hpol] at hstep; cases hstep
  | some p =>
      unfold WellFormed at hwf
      rw [hpol] at hwf hstep
      dsimp only at hstep
      split at hstep
      · cases hstep
      · split at hstep
        · cases hstep
        · split at hstep
          · cases hstep
          · split at hstep
            · cases hstep
            · cases hunres : checkedSub s.vaultBalance p.reserved with
              | error _ => rw [hunres] at hstep; cases hstep
              | ok unreserved =>
                  rw [hunres] at hstep
                  dsimp only at hstep
                  split at hstep
                  · cases hstep
                  · rename_i hle_unres
                    cases hnvb : checkedSub s.vaultBalance amount with
                    | error _ => rw [hnvb] at hstep; cases hstep
                    | ok newVault =>
                        rw [hnvb] at hstep
                        cases hstep
                        have ⟨hunres_sub, hunres_eq⟩ := checkedSub_eq_ok hunres
                        have ⟨hnvb_sub, hnvb_eq⟩ := checkedSub_eq_ok hnvb
                        dsimp only [WellFormed]
                        exact
                          { hwf with
                            vault_le_u64 := by
                              have hv := hwf.vault_le_u64
                              dsimp only
                              omega
                            solvency := by dsimp only; omega }

/-- Theorem 2.10: ENV strayDeposit preserves WellFormed. -/
theorem strayDeposit_preserves_wellFormed
    (s s' : WorldState)
    (amount : Nat)
    (hwf : WellFormed s)
    (hstep : strayDeposit s amount = .ok s') :
    WellFormed s' := by
  unfold strayDeposit at hstep
  cases hpol : s.policy with
  | none => rw [hpol] at hstep; cases hstep
  | some p =>
      unfold WellFormed at hwf
      rw [hpol] at hwf hstep
      dsimp only at hstep
      cases hadd : checkedAdd s.vaultBalance amount with
      | error _ => rw [hadd] at hstep; cases hstep
      | ok newVault =>
          rw [hadd] at hstep
          cases hstep
          have ⟨hbal_eq, hbal_le⟩ := checkedAdd_eq_ok hadd
          dsimp only [WellFormed]
          exact
            { hwf with
              vault_le_u64 := by dsimp only; omega
              solvency := by
                have hsolv := hwf.solvency
                dsimp only
                omega }

/-- Theorem 3: Every single valid step preserves WellFormed. -/
theorem step_preserves_wellFormed
    (s s' : WorldState)
    (ix : Instruction)
    (hwf : WellFormed s)
    (hstep : step s ix = .ok s') :
    WellFormed s' := by
  cases ix with
  | initializePolicy owner policyId mint vault lifetimeLimit tokenProgram bump =>
      exact initializePolicy_preserves_wellFormed s s' owner policyId mint vault lifetimeLimit
        tokenProgram bump hwf hstep
  | deposit caller mint amount tokenProgram =>
      exact deposit_preserves_wellFormed s s' caller mint amount tokenProgram hwf hstep
  | grantAgent caller agent recipientTokenAccount recipientMint tokenProgram grantLimit bump =>
      exact grantAgent_preserves_wellFormed s s' caller agent recipientTokenAccount recipientMint
        tokenProgram grantLimit bump hwf hstep
  | directPay caller agent paymentId mint recipientTokenAccount amount tokenProgram receiptBump =>
      exact directPay_preserves_wellFormed s s' caller agent paymentId mint recipientTokenAccount
        amount tokenProgram receiptBump hwf hstep
  | reserveSession caller agent sessionId maximum expiresAt now sessionBump =>
      exact reserveSession_preserves_wellFormed s s' caller agent sessionId maximum expiresAt now
        sessionBump hwf hstep
  | settleSession caller agent sessionId mint recipientTokenAccount amount now tokenProgram =>
      exact settleSession_preserves_wellFormed s s' caller agent sessionId mint
        recipientTokenAccount amount now tokenProgram hwf hstep
  | revokeAgent caller agent =>
      exact revokeAgent_preserves_wellFormed s s' caller agent hwf hstep
  | closeSession caller agent sessionId now =>
      exact closeSession_preserves_wellFormed s s' caller agent sessionId now hwf hstep
  | withdrawUnreserved caller mint amount tokenProgram =>
      exact withdrawUnreserved_preserves_wellFormed s s' caller mint amount tokenProgram hwf hstep
  | strayDeposit amount =>
      exact strayDeposit_preserves_wellFormed s s' amount hwf hstep

/-- Theorem 4: Inductive lift of WellFormed preservation over arbitrary instruction traces. -/
theorem trace_preserves_wellFormed
    (s s' : WorldState)
    (ixs : List Instruction)
    (hwf : WellFormed s)
    (htrace : execTrace s ixs = .ok s') :
    WellFormed s' := by
  induction ixs generalizing s with
  | nil =>
      cases htrace
      exact hwf
  | cons ix rest ih =>
      unfold execTrace at htrace
      cases hstep : step s ix with
      | error _ => rw [hstep] at htrace; cases htrace
      | ok sMid =>
          rw [hstep] at htrace
          exact ih sMid (step_preserves_wellFormed s sMid ix hwf hstep) htrace

/-- Theorem 5.1: Once a receipt for (grant, paymentId) exists, directPay cannot succeed again. -/
theorem directPay_replay_impossible
    (s : WorldState)
    (p : Policy)
    (caller agent : Pubkey)
    (paymentId : PaymentId)
    (mint recipientTokenAccount : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram)
    (receiptBump : Nat)
    (hpol : s.policy = some p)
    (hexists : (findReceipt s.receipts
      { grant := { policy := p.key, agent := agent }, paymentId := paymentId }).isSome) :
    ∃ e, directPay s caller agent paymentId mint recipientTokenAccount amount tokenProgram receiptBump = .error e := by
  unfold directPay
  rw [hpol]
  dsimp only
  by_cases h1 : (tokenProgram != .legacySpl) = true
  · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
  · rw [ite_eq_right h1]
    by_cases h2 : (mint != p.mint) = true
    · rw [ite_eq_left h2]; exact ⟨_, rfl⟩
    · rw [ite_eq_right h2]
      by_cases h3 : (caller != agent) = true
      · rw [ite_eq_left h3]; exact ⟨_, rfl⟩
      · rw [ite_eq_right h3]
        cases hfg : findGrant s.grants { policy := p.key, agent := agent } with
        | none => exact ⟨_, rfl⟩
        | some g =>
            dsimp only
            by_cases h4 : (!g.active) = true
            · rw [ite_eq_left h4]; exact ⟨_, rfl⟩
            · rw [ite_eq_right h4]
              by_cases h5 : (recipientTokenAccount != g.recipientTokenAccount) = true
              · rw [ite_eq_left h5]; exact ⟨_, rfl⟩
              · rw [ite_eq_right h5]
                by_cases h6 : paymentId > U64_MAX
                · rw [ite_eq_left h6]; exact ⟨_, rfl⟩
                · rw [ite_eq_right h6]
                  by_cases h7 : receiptBump > U8_MAX
                  · rw [ite_eq_left h7]; exact ⟨_, rfl⟩
                  · rw [ite_eq_right h7]
                    by_cases h8 : (amount == 0 || decide (amount > U64_MAX)) = true
                    · rw [ite_eq_left h8]; exact ⟨_, rfl⟩
                    · rw [ite_eq_right h8]
                      cases hfr : findReceipt s.receipts
                          { grant := { policy := p.key, agent := agent }, paymentId := paymentId } with
                      | none => simp [hfr] at hexists
                      | some _ => exact ⟨_, rfl⟩

/-- Theorem 5.2: Once a session for (grant, sessionId) exists, reserveSession cannot succeed again. -/
theorem reserveSession_replay_impossible
    (s : WorldState)
    (p : Policy)
    (caller agent : Pubkey)
    (sessionId : SessionId)
    (maximum : Nat)
    (expiresAt now : Timestamp)
    (sessionBump : Nat)
    (hpol : s.policy = some p)
    (hexists : (findSession s.sessions
      { grant := { policy := p.key, agent := agent }, sessionId := sessionId }).isSome) :
    ∃ e, reserveSession s caller agent sessionId maximum expiresAt now sessionBump = .error e := by
  unfold reserveSession
  rw [hpol]
  dsimp only
  by_cases h1 : (caller != agent) = true
  · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
  · rw [ite_eq_right h1]
    cases hfg : findGrant s.grants { policy := p.key, agent := agent } with
    | none => exact ⟨_, rfl⟩
    | some g =>
        dsimp only
        by_cases h2 : (!g.active) = true
        · rw [ite_eq_left h2]; exact ⟨_, rfl⟩
        · rw [ite_eq_right h2]
          by_cases h3 : sessionId > U64_MAX
          · rw [ite_eq_left h3]; exact ⟨_, rfl⟩
          · rw [ite_eq_right h3]
            by_cases h4 : sessionBump > U8_MAX
            · rw [ite_eq_left h4]; exact ⟨_, rfl⟩
            · rw [ite_eq_right h4]
              by_cases h5 : (maximum == 0 || decide (maximum > U64_MAX)) = true
              · rw [ite_eq_left h5]; exact ⟨_, rfl⟩
              · rw [ite_eq_right h5]
                by_cases h6 : (!(decide (expiresAt > now))) = true
                · rw [ite_eq_left h6]; exact ⟨_, rfl⟩
                · rw [ite_eq_right h6]
                  cases hfs : findSession s.sessions
                      { grant := { policy := p.key, agent := agent }, sessionId := sessionId } with
                  | none => simp [hfs] at hexists
                  | some _ => exact ⟨_, rfl⟩

/-- Theorem 5.3a: A revoked grant (active = false) always blocks directPay. -/
theorem revoked_grant_blocks_directPay
    (s : WorldState)
    (p : Policy)
    (g : Grant)
    (caller agent : Pubkey)
    (paymentId : PaymentId)
    (mint recipientTokenAccount : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram)
    (receiptBump : Nat)
    (hpol : s.policy = some p)
    (hfg : findGrant s.grants { policy := p.key, agent := agent } = some g)
    (hinactive : g.active = false) :
    ∃ e, directPay s caller agent paymentId mint recipientTokenAccount amount tokenProgram receiptBump = .error e := by
  unfold directPay
  rw [hpol]
  dsimp only
  by_cases h1 : (tokenProgram != .legacySpl) = true
  · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
  · rw [ite_eq_right h1]
    by_cases h2 : (mint != p.mint) = true
    · rw [ite_eq_left h2]; exact ⟨_, rfl⟩
    · rw [ite_eq_right h2]
      by_cases h3 : (caller != agent) = true
      · rw [ite_eq_left h3]; exact ⟨_, rfl⟩
      · rw [ite_eq_right h3, hfg]
        dsimp only
        have hact : (!g.active) = true := by simp [hinactive]
        rw [ite_eq_left hact]
        exact ⟨_, rfl⟩

/-- Theorem 5.3b: Under valid token program, mint, and agent auth, a revoked grant specifically
    fails directPay with Error.grantInactive before receipt uniqueness is checked. -/
theorem revoked_grant_directPay_returns_grantInactive
    (s : WorldState)
    (p : Policy)
    (g : Grant)
    (agent : Pubkey)
    (paymentId : PaymentId)
    (recipientTokenAccount : Pubkey)
    (amount receiptBump : Nat)
    (hpol : s.policy = some p)
    (hfg : findGrant s.grants { policy := p.key, agent := agent } = some g)
    (hinactive : g.active = false) :
    directPay s agent agent paymentId p.mint recipientTokenAccount amount .legacySpl receiptBump =
      .error .grantInactive := by
  unfold directPay
  rw [hpol]
  dsimp only
  simp only [bne_self_eq_false, Bool.false_eq_true, ↓reduceIte, hfg, hinactive, Bool.not_false]

/-- Theorem 5.4a: A revoked grant (active = false) always blocks reserveSession. -/
theorem revoked_grant_blocks_reserveSession
    (s : WorldState)
    (p : Policy)
    (g : Grant)
    (caller agent : Pubkey)
    (sessionId : SessionId)
    (maximum : Nat)
    (expiresAt now : Timestamp)
    (sessionBump : Nat)
    (hpol : s.policy = some p)
    (hfg : findGrant s.grants { policy := p.key, agent := agent } = some g)
    (hinactive : g.active = false) :
    ∃ e, reserveSession s caller agent sessionId maximum expiresAt now sessionBump = .error e := by
  unfold reserveSession
  rw [hpol]
  dsimp only
  by_cases h1 : (caller != agent) = true
  · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
  · rw [ite_eq_right h1, hfg]
    dsimp only
    have hact : (!g.active) = true := by simp [hinactive]
    rw [ite_eq_left hact]
    exact ⟨_, rfl⟩

/-- Theorem 5.4b: Under valid agent auth, a revoked grant specifically fails reserveSession with
    Error.grantInactive before session id uniqueness is checked. -/
theorem revoked_grant_reserveSession_returns_grantInactive
    (s : WorldState)
    (p : Policy)
    (g : Grant)
    (agent : Pubkey)
    (sessionId : SessionId)
    (maximum : Nat)
    (expiresAt now : Timestamp)
    (sessionBump : Nat)
    (hpol : s.policy = some p)
    (hfg : findGrant s.grants { policy := p.key, agent := agent } = some g)
    (hinactive : g.active = false) :
    reserveSession s agent agent sessionId maximum expiresAt now sessionBump =
      .error .grantInactive := by
  unfold reserveSession
  rw [hpol]
  dsimp only
  simp only [bne_self_eq_false, Bool.false_eq_true, ↓reduceIte, hfg, hinactive, Bool.not_false]

/-- Theorem 5.5: Even after grant revocation (g.active = false), settling an Open unexpired session
    and closing an Open session remain callable and succeed on any WellFormed state. -/
theorem revoked_grant_allows_settle_and_close
    (s : WorldState)
    (p : Policy)
    (g : Grant)
    (sess : Session)
    (agent : Pubkey)
    (sessionId : SessionId)
    (hwf : WellFormed s)
    (hpol : s.policy = some p)
    (hfg : findGrant s.grants { policy := p.key, agent := agent } = some g)
    (_hinactive : g.active = false)
    (hfs : findSession s.sessions
      { grant := { policy := p.key, agent := agent }, sessionId := sessionId } = some sess)
    (hopen : sess.status = .Open) :
    (∀ amount now, now < sess.expiresAt -> 0 < amount -> amount <= sess.maximum ->
      ∃ s', settleSession s agent agent sessionId p.mint g.recipientTokenAccount amount now .legacySpl = .ok s') ∧
    (∀ caller now, (caller = p.owner ∨ now >= sess.expiresAt) ->
      ∃ s', closeSession s caller agent sessionId now = .ok s') := by
  unfold WellFormed at hwf
  rw [hpol] at hwf
  have ⟨hg_mem, hg_key⟩ := findGrant_some_mem hfg
  have ⟨hs_mem, hs_key⟩ := findSession_some_mem hfs
  have hs_bounds := hwf.sessions_bounds sess hs_mem
  have hs_grant : sess.grant = g.key := by
    have h1 : sess.grant = { policy := p.key, agent := agent } :=
      congrArg SessionKey.grant hs_key
    exact h1.trans hg_key.symm
  have hmax_le_gres : sess.maximum <= g.reserved := by
    have hsum := hwf.conservation_sessions g hg_mem
    have hle := openSessionMaximum_le_sum (gk := g.key) hs_mem
    have hopen_val : openSessionMaximum g.key sess = sess.maximum := by
      unfold openSessionMaximum
      simp [hs_grant, hopen]
    rw [hopen_val, hsum] at hle
    exact hle
  have hgres_le_pres : g.reserved <= p.reserved := by
    have hsum := hwf.conservation_reserved
    have hle := grant_reserved_le_sum hg_mem
    omega
  have hmax_le_pres : sess.maximum <= p.reserved := Nat.le_trans hmax_le_gres hgres_le_pres
  constructor
  · intro amount now hlt hpos hle_max
    have hamt_le_u64 : amount <= U64_MAX := Nat.le_trans hle_max hs_bounds.2.2.1
    have hp_spent_ok : p.spent + amount <= U64_MAX := by
      have hoc := hwf.org_cap
      have hp_lim := hwf.policy_bounds.2.2.1
      omega
    have hg_spent_ok : g.spent + amount <= U64_MAX := by
      have hgc := hwf.grant_cap g hg_mem
      have hg_lim := (hwf.grants_bounds g hg_mem).2.1
      omega
    have hamt_le_vault : amount <= s.vaultBalance := by
      have hsolv := hwf.solvency
      omega
    unfold settleSession
    rw [hpol]
    dsimp only
    simp only [bne_self_eq_false, Bool.false_eq_true, ↓reduceIte, hfg, hfs, hopen]
    have hnot_lt : (!(decide (now < sess.expiresAt))) = false := by
      simp [hlt]
    have hamt_ok : (amount == 0 || decide (amount > U64_MAX)) = false := by
      simp only [Bool.or_eq_false_iff, beq_eq_false_iff_ne, decide_eq_false_iff_not]
      omega
    have hgt_max : ¬ (amount > sess.maximum) := by omega
    simp only [hnot_lt, hamt_ok, hgt_max, Bool.false_eq_true, ↓reduceIte,
      checkedSub_of_le hmax_le_pres, checkedAdd_of_le hp_spent_ok,
      checkedSub_of_le hmax_le_gres, checkedAdd_of_le hg_spent_ok,
      checkedSub_of_le hamt_le_vault]
    exact ⟨_, rfl⟩
  · intro caller now hauth
    unfold closeSession
    rw [hpol]
    dsimp only
    simp only [hfg, hfs, hopen, bne_self_eq_false, Bool.false_eq_true, ↓reduceIte]
    have hauth_ok : (!(caller == p.owner || decide (now >= sess.expiresAt))) = false := by
      simp only [Bool.not_eq_false', Bool.or_eq_true, beq_iff_eq, decide_eq_true_eq]
      exact hauth
    simp only [hauth_ok, Bool.false_eq_true, ↓reduceIte,
      checkedSub_of_le hmax_le_pres, checkedSub_of_le hmax_le_gres]
    exact ⟨_, rfl⟩

/-- Theorem 5.6: Once a session is terminal (Settled or Closed), no step mutates it, and both
    settleSession and closeSession fail on it. -/
theorem terminal_session_immutable
    (s : WorldState)
    (p : Policy)
    (agent : Pubkey)
    (sessionId : SessionId)
    (sess : Session)
    (_hwf : WellFormed s)
    (hpol : s.policy = some p)
    (hfs : findSession s.sessions
      { grant := { policy := p.key, agent := agent }, sessionId := sessionId } = some sess)
    (hterm : sess.status ≠ .Open) :
    (∀ ix s', step s ix = .ok s' ->
      findSession s'.sessions
        { grant := { policy := p.key, agent := agent }, sessionId := sessionId } = some sess) ∧
    (∀ caller mint recip amount now tp,
      ∃ e, settleSession s caller agent sessionId mint recip amount now tp = .error e) ∧
    (∀ caller now,
      ∃ e, closeSession s caller agent sessionId now = .error e) := by
  let sk : SessionKey := { grant := { policy := p.key, agent := agent }, sessionId := sessionId }
  refine ⟨?_, ?_, ?_⟩
  · intro ix s' hstep
    cases ix with
    | initializePolicy owner policyId mint vault lifetimeLimit tokenProgram bump =>
        unfold step initializePolicy at hstep
        rw [hpol] at hstep; cases hstep
    | deposit caller mint amount tokenProgram =>
        unfold step deposit at hstep
        rw [hpol] at hstep; dsimp only at hstep
        split at hstep
        · cases hstep
        · split at hstep
          · cases hstep
          · split at hstep
            · cases hstep
            · split at hstep
              · cases hstep
              · cases hadd : checkedAdd s.vaultBalance amount with
                | error _ => rw [hadd] at hstep; cases hstep
                | ok _ => rw [hadd] at hstep; cases hstep; exact hfs
    | grantAgent caller ag recip rmint tp glim bump =>
        unfold step grantAgent at hstep
        rw [hpol] at hstep; dsimp only at hstep
        split at hstep
        · cases hstep
        · split at hstep
          · cases hstep
          · split at hstep
            · cases hstep
            · split at hstep
              · cases hstep
              · split at hstep
                · cases hstep
                · split at hstep
                  · cases hstep
                  · cases hfg : findGrant s.grants { policy := p.key, agent := ag } with
                    | some _ => rw [hfg] at hstep; cases hstep
                    | none => rw [hfg] at hstep; cases hstep; exact hfs
    | directPay caller ag pid mint recip amt tp rbump =>
        unfold step directPay at hstep
        rw [hpol] at hstep; dsimp only at hstep
        by_cases htp : (tp != .legacySpl) = true
        · rw [ite_eq_left htp] at hstep; cases hstep
        · rw [ite_eq_right htp] at hstep
          by_cases hmint : (mint != p.mint) = true
          · rw [ite_eq_left hmint] at hstep; cases hstep
          · rw [ite_eq_right hmint] at hstep
            by_cases hauth : (caller != ag) = true
            · rw [ite_eq_left hauth] at hstep; cases hstep
            · rw [ite_eq_right hauth] at hstep
              cases hfg : findGrant s.grants { policy := p.key, agent := ag } with
              | none => rw [hfg] at hstep; cases hstep
              | some g =>
                  rw [hfg] at hstep; dsimp only at hstep
                  by_cases hact : (!g.active) = true
                  · rw [ite_eq_left hact] at hstep; cases hstep
                  · rw [ite_eq_right hact] at hstep
                    by_cases hrec : (recip != g.recipientTokenAccount) = true
                    · rw [ite_eq_left hrec] at hstep; cases hstep
                    · rw [ite_eq_right hrec] at hstep
                      by_cases hpid : pid > U64_MAX
                      · rw [ite_eq_left hpid] at hstep; cases hstep
                      · rw [ite_eq_right hpid] at hstep
                        by_cases hrbump : rbump > U8_MAX
                        · rw [ite_eq_left hrbump] at hstep; cases hstep
                        · rw [ite_eq_right hrbump] at hstep
                          by_cases hamt : (amt == 0 || decide (amt > U64_MAX)) = true
                          · rw [ite_eq_left hamt] at hstep; cases hstep
                          · rw [ite_eq_right hamt] at hstep
                            cases hfr : findReceipt s.receipts
                                { grant := { policy := p.key, agent := ag }, paymentId := pid } with
                            | some _ => rw [hfr] at hstep; cases hstep
                            | none =>
                                rw [hfr] at hstep; dsimp only at hstep
                                cases h1 : checkedAdd p.spent p.reserved with
                                | error _ => rw [h1] at hstep; cases hstep
                                | ok pu =>
                                    rw [h1] at hstep; dsimp only at hstep
                                    cases h2 : checkedSub p.lifetimeLimit pu with
                                    | error _ => rw [h2] at hstep; cases hstep
                                    | ok orgRem =>
                                        rw [h2] at hstep; dsimp only at hstep
                                        by_cases horg : amt > orgRem
                                        · rw [ite_eq_left horg] at hstep; cases hstep
                                        · rw [ite_eq_right horg] at hstep
                                          cases h3 : checkedAdd g.spent g.reserved with
                                          | error _ => rw [h3] at hstep; cases hstep
                                          | ok gu =>
                                              rw [h3] at hstep; dsimp only at hstep
                                              cases h4 : checkedSub g.lifetimeLimit gu with
                                              | error _ => rw [h4] at hstep; cases hstep
                                              | ok grantRem =>
                                                  rw [h4] at hstep; dsimp only at hstep
                                                  by_cases hgr : amt > grantRem
                                                  · rw [ite_eq_left hgr] at hstep; cases hstep
                                                  · rw [ite_eq_right hgr] at hstep
                                                    cases h5 : checkedSub s.vaultBalance p.reserved with
                                                    | error _ => rw [h5] at hstep; cases hstep
                                                    | ok unres =>
                                                        rw [h5] at hstep; dsimp only at hstep
                                                        by_cases hunr : amt > unres
                                                        · rw [ite_eq_left hunr] at hstep; cases hstep
                                                        · rw [ite_eq_right hunr] at hstep
                                                          cases h6 : checkedAdd p.spent amt with
                                                          | error _ => rw [h6] at hstep; cases hstep
                                                          | ok _ =>
                                                              rw [h6] at hstep; dsimp only at hstep
                                                              cases h7 : checkedAdd g.spent amt with
                                                              | error _ => rw [h7] at hstep; cases hstep
                                                              | ok _ =>
                                                                  rw [h7] at hstep; dsimp only at hstep
                                                                  cases h8 : checkedSub s.vaultBalance amt with
                                                                  | error _ => rw [h8] at hstep; cases hstep
                                                                  | ok _ => rw [h8] at hstep; cases hstep; exact hfs
    | reserveSession caller ag sid max exp now sbump =>
        unfold step reserveSession at hstep
        rw [hpol] at hstep; dsimp only at hstep
        by_cases hauth : (caller != ag) = true
        · rw [ite_eq_left hauth] at hstep; cases hstep
        · rw [ite_eq_right hauth] at hstep
          cases hfg : findGrant s.grants { policy := p.key, agent := ag } with
          | none => rw [hfg] at hstep; cases hstep
          | some g =>
              rw [hfg] at hstep; dsimp only at hstep
              by_cases hact : (!g.active) = true
              · rw [ite_eq_left hact] at hstep; cases hstep
              · rw [ite_eq_right hact] at hstep
                by_cases hsid : sid > U64_MAX
                · rw [ite_eq_left hsid] at hstep; cases hstep
                · rw [ite_eq_right hsid] at hstep
                  by_cases hsbump : sbump > U8_MAX
                  · rw [ite_eq_left hsbump] at hstep; cases hstep
                  · rw [ite_eq_right hsbump] at hstep
                    by_cases hmax : (max == 0 || decide (max > U64_MAX)) = true
                    · rw [ite_eq_left hmax] at hstep; cases hstep
                    · rw [ite_eq_right hmax] at hstep
                      by_cases hexp : (!(decide (exp > now))) = true
                      · rw [ite_eq_left hexp] at hstep; cases hstep
                      · rw [ite_eq_right hexp] at hstep
                        cases hfs_new : findSession s.sessions
                            { grant := { policy := p.key, agent := ag }, sessionId := sid } with
                        | some _ => rw [hfs_new] at hstep; cases hstep
                        | none =>
                            rw [hfs_new] at hstep; dsimp only at hstep
                            cases h1 : checkedAdd p.spent p.reserved with
                            | error _ => rw [h1] at hstep; cases hstep
                            | ok pu =>
                                rw [h1] at hstep; dsimp only at hstep
                                cases h2 : checkedSub p.lifetimeLimit pu with
                                | error _ => rw [h2] at hstep; cases hstep
                                | ok orgRem =>
                                    rw [h2] at hstep; dsimp only at hstep
                                    by_cases horg : max > orgRem
                                    · rw [ite_eq_left horg] at hstep; cases hstep
                                    · rw [ite_eq_right horg] at hstep
                                      cases h3 : checkedAdd g.spent g.reserved with
                                      | error _ => rw [h3] at hstep; cases hstep
                                      | ok gu =>
                                          rw [h3] at hstep; dsimp only at hstep
                                          cases h4 : checkedSub g.lifetimeLimit gu with
                                          | error _ => rw [h4] at hstep; cases hstep
                                          | ok grantRem =>
                                              rw [h4] at hstep; dsimp only at hstep
                                              by_cases hgr : max > grantRem
                                              · rw [ite_eq_left hgr] at hstep; cases hstep
                                              · rw [ite_eq_right hgr] at hstep
                                                cases h5 : checkedSub s.vaultBalance p.reserved with
                                                | error _ => rw [h5] at hstep; cases hstep
                                                | ok unres =>
                                                    rw [h5] at hstep; dsimp only at hstep
                                                    by_cases hunr : max > unres
                                                    · rw [ite_eq_left hunr] at hstep; cases hstep
                                                    · rw [ite_eq_right hunr] at hstep
                                                      cases h6 : checkedAdd p.reserved max with
                                                      | error _ => rw [h6] at hstep; cases hstep
                                                      | ok _ =>
                                                          rw [h6] at hstep; dsimp only at hstep
                                                          cases h7 : checkedAdd g.reserved max with
                                                          | error _ => rw [h7] at hstep; cases hstep
                                                          | ok _ =>
                                                              rw [h7] at hstep
                                                              cases hstep
                                                              have hne :
                                                                  ({ grant := { policy := p.key, agent := ag }, sessionId := sid } : SessionKey) ≠ sk := by
                                                                intro heq
                                                                rw [heq] at hfs_new
                                                                simp [sk, hfs] at hfs_new
                                                              dsimp only
                                                              unfold findSession
                                                              have hbeq :
                                                                  (({ grant := { policy := p.key, agent := ag }, sessionId := sid } : SessionKey) == sk) = false :=
                                                                beq_false_of_ne hne
                                                              simp only [Session.key, sk, hbeq, Bool.false_eq_true, ↓reduceIte]
                                                              exact hfs
    | settleSession caller ag sid mint recip amt now tp =>
        unfold step settleSession at hstep
        rw [hpol] at hstep; dsimp only at hstep
        by_cases htp : (tp != .legacySpl) = true
        · rw [ite_eq_left htp] at hstep; cases hstep
        · rw [ite_eq_right htp] at hstep
          by_cases hmint : (mint != p.mint) = true
          · rw [ite_eq_left hmint] at hstep; cases hstep
          · rw [ite_eq_right hmint] at hstep
            by_cases hauth : (caller != ag) = true
            · rw [ite_eq_left hauth] at hstep; cases hstep
            · rw [ite_eq_right hauth] at hstep
              cases hfg : findGrant s.grants { policy := p.key, agent := ag } with
              | none => rw [hfg] at hstep; cases hstep
              | some g =>
                  rw [hfg] at hstep; dsimp only at hstep
                  by_cases hrec : (recip != g.recipientTokenAccount) = true
                  · rw [ite_eq_left hrec] at hstep; cases hstep
                  · rw [ite_eq_right hrec] at hstep
                    cases hfs2 : findSession s.sessions
                        { grant := { policy := p.key, agent := ag }, sessionId := sid } with
                    | none => rw [hfs2] at hstep; cases hstep
                    | some sess2 =>
                        rw [hfs2] at hstep; dsimp only at hstep
                        by_cases hopen2 : (sess2.status != .Open) = true
                        · rw [ite_eq_left hopen2] at hstep; cases hstep
                        · rw [ite_eq_right hopen2] at hstep
                          by_cases hexp2 : (!(decide (now < sess2.expiresAt))) = true
                          · rw [ite_eq_left hexp2] at hstep; cases hstep
                          · rw [ite_eq_right hexp2] at hstep
                            by_cases hamt2 : (amt == 0 || decide (amt > U64_MAX)) = true
                            · rw [ite_eq_left hamt2] at hstep; cases hstep
                            · rw [ite_eq_right hamt2] at hstep
                              by_cases hmax2 : amt > sess2.maximum
                              · rw [ite_eq_left hmax2] at hstep; cases hstep
                              · rw [ite_eq_right hmax2] at hstep
                                cases h1 : checkedSub p.reserved sess2.maximum with
                                | error _ => rw [h1] at hstep; cases hstep
                                | ok _ =>
                                    rw [h1] at hstep; dsimp only at hstep
                                    cases h2 : checkedAdd p.spent amt with
                                    | error _ => rw [h2] at hstep; cases hstep
                                    | ok _ =>
                                        rw [h2] at hstep; dsimp only at hstep
                                        cases h3 : checkedSub g.reserved sess2.maximum with
                                        | error _ => rw [h3] at hstep; cases hstep
                                        | ok _ =>
                                            rw [h3] at hstep; dsimp only at hstep
                                            cases h4 : checkedAdd g.spent amt with
                                            | error _ => rw [h4] at hstep; cases hstep
                                            | ok _ =>
                                                rw [h4] at hstep; dsimp only at hstep
                                                cases h5 : checkedSub s.vaultBalance amt with
                                                | error _ => rw [h5] at hstep; cases hstep
                                                | ok _ =>
                                                    rw [h5] at hstep
                                                    cases hstep
                                                    have hopen2_eq : sess2.status = .Open := by
                                                      simpa [bne_iff_ne] using hopen2
                                                    have ⟨_, hs2_key⟩ := findSession_some_mem hfs2
                                                    have hne : sk ≠ ({ sess2 with settledAmount := amt, status := .Settled } : Session).key := by
                                                      intro heq
                                                      have hkeq : sk = { grant := { policy := p.key, agent := ag }, sessionId := sid } :=
                                                        heq.trans hs2_key
                                                      rw [← hkeq] at hfs2
                                                      rw [hfs] at hfs2
                                                      cases hfs2
                                                      exact hterm hopen2_eq
                                                    dsimp only
                                                    rw [findSession_updateSession_ne hne]
                                                    exact hfs
    | revokeAgent caller ag =>
        unfold step revokeAgent at hstep
        rw [hpol] at hstep; dsimp only at hstep
        split at hstep
        · cases hstep
        · cases hfg : findGrant s.grants { policy := p.key, agent := ag } with
          | none => rw [hfg] at hstep; cases hstep
          | some _ => rw [hfg] at hstep; cases hstep; exact hfs
    | closeSession caller ag sid now =>
        unfold step closeSession at hstep
        rw [hpol] at hstep; dsimp only at hstep
        cases hfg : findGrant s.grants { policy := p.key, agent := ag } with
        | none => rw [hfg] at hstep; cases hstep
        | some g =>
            rw [hfg] at hstep; dsimp only at hstep
            cases hfs2 : findSession s.sessions
                { grant := { policy := p.key, agent := ag }, sessionId := sid } with
            | none => rw [hfs2] at hstep; cases hstep
            | some sess2 =>
                rw [hfs2] at hstep; dsimp only at hstep
                split at hstep
                · cases hstep
                · rename_i hopen2
                  split at hstep
                  · cases hstep
                  · cases h1 : checkedSub p.reserved sess2.maximum with
                    | error _ => rw [h1] at hstep; cases hstep
                    | ok _ =>
                        rw [h1] at hstep; dsimp only at hstep
                        cases h2 : checkedSub g.reserved sess2.maximum with
                        | error _ => rw [h2] at hstep; cases hstep
                        | ok _ =>
                            rw [h2] at hstep
                            cases hstep
                            have hopen2_eq : sess2.status = .Open := by
                              simpa [bne_iff_ne] using hopen2
                            have ⟨_, hs2_key⟩ := findSession_some_mem hfs2
                            have hne : sk ≠ ({ sess2 with status := .Closed } : Session).key := by
                              intro heq
                              have hkeq : sk = { grant := { policy := p.key, agent := ag }, sessionId := sid } :=
                                heq.trans hs2_key
                              rw [← hkeq] at hfs2
                              rw [hfs] at hfs2
                              cases hfs2
                              exact hterm hopen2_eq
                            dsimp only
                            rw [findSession_updateSession_ne hne]
                            exact hfs
    | withdrawUnreserved caller mint amt tp =>
        unfold step withdrawUnreserved at hstep
        rw [hpol] at hstep; dsimp only at hstep
        split at hstep
        · cases hstep
        · split at hstep
          · cases hstep
          · split at hstep
            · cases hstep
            · split at hstep
              · cases hstep
              · cases h1 : checkedSub s.vaultBalance p.reserved with
                | error _ => rw [h1] at hstep; cases hstep
                | ok _ =>
                    rw [h1] at hstep; dsimp only at hstep
                    split at hstep
                    · cases hstep
                    · cases h2 : checkedSub s.vaultBalance amt with
                      | error _ => rw [h2] at hstep; cases hstep
                      | ok _ => rw [h2] at hstep; cases hstep; exact hfs
    | strayDeposit amt =>
        unfold step strayDeposit at hstep
        rw [hpol] at hstep; dsimp only at hstep
        cases h1 : checkedAdd s.vaultBalance amt with
        | error _ => rw [h1] at hstep; cases hstep
        | ok _ => rw [h1] at hstep; cases hstep; exact hfs
  · intro caller mint recip amount now tp
    unfold settleSession
    rw [hpol]; dsimp only
    by_cases h1 : (tp != .legacySpl) = true
    · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
    · rw [ite_eq_right h1]
      by_cases h2 : (mint != p.mint) = true
      · rw [ite_eq_left h2]; exact ⟨_, rfl⟩
      · rw [ite_eq_right h2]
        by_cases h3 : (caller != agent) = true
        · rw [ite_eq_left h3]; exact ⟨_, rfl⟩
        · rw [ite_eq_right h3]
          cases hfg : findGrant s.grants { policy := p.key, agent := agent } with
          | none => exact ⟨_, rfl⟩
          | some g =>
              dsimp only
              by_cases h4 : (recip != g.recipientTokenAccount) = true
              · rw [ite_eq_left h4]; exact ⟨_, rfl⟩
              · rw [ite_eq_right h4, hfs]
                dsimp only
                have hbne : (sess.status != .Open) = true := bne_iff_ne.mpr hterm
                rw [ite_eq_left hbne]
                exact ⟨_, rfl⟩
  · intro caller now
    unfold closeSession
    rw [hpol]; dsimp only
    cases hfg : findGrant s.grants { policy := p.key, agent := agent } with
    | none => exact ⟨_, rfl⟩
    | some _ =>
        dsimp only
        rw [hfs]
        dsimp only
        have hbne : (sess.status != .Open) = true := bne_iff_ne.mpr hterm
        rw [ite_eq_left hbne]
        exact ⟨_, rfl⟩

/-- Theorem 5.7: External strayDeposit never modifies policy limits, spent, reserved, or grants. -/
theorem strayDeposit_preserves_caps
    (s s' : WorldState)
    (p : Policy)
    (amount : Nat)
    (hpol : s.policy = some p)
    (hstep : strayDeposit s amount = .ok s') :
    s'.policy = some p ∧
    s'.grants = s.grants ∧
    s'.sessions = s.sessions ∧
    s'.receipts = s.receipts ∧
    s'.vaultBalance = s.vaultBalance + amount := by
  unfold strayDeposit at hstep
  rw [hpol] at hstep
  dsimp only at hstep
  cases hadd : checkedAdd s.vaultBalance amount with
  | error _ => rw [hadd] at hstep; cases hstep
  | ok newBal =>
      rw [hadd] at hstep
      cases hstep
      have ⟨hbal_eq, _⟩ := checkedAdd_eq_ok hadd
      exact ⟨rfl, rfl, rfl, rfl, hbal_eq⟩

/-- Theorem 5.8: withdrawUnreserved leaves policy spent and reserved unchanged and preserves
    solvency (policy.reserved <= vaultBalance). -/
theorem withdrawUnreserved_preserves_solvency
    (s s' : WorldState)
    (p : Policy)
    (caller mint : Pubkey)
    (amount : Nat)
    (tokenProgram : TokenProgram)
    (hpol : s.policy = some p)
    (hstep : withdrawUnreserved s caller mint amount tokenProgram = .ok s') :
    s'.policy = some p ∧
    s'.vaultBalance = s.vaultBalance - amount ∧
    p.reserved <= s'.vaultBalance := by
  unfold withdrawUnreserved at hstep
  rw [hpol] at hstep
  dsimp only at hstep
  split at hstep
  · cases hstep
  · split at hstep
    · cases hstep
    · split at hstep
      · cases hstep
      · split at hstep
        · cases hstep
        · cases hunres : checkedSub s.vaultBalance p.reserved with
          | error _ => rw [hunres] at hstep; cases hstep
          | ok unreserved =>
              rw [hunres] at hstep
              dsimp only at hstep
              split at hstep
              · cases hstep
              · rename_i hle_unres
                cases hnvb : checkedSub s.vaultBalance amount with
                | error _ => rw [hnvb] at hstep; cases hstep
                | ok newVault =>
                    rw [hnvb] at hstep
                    cases hstep
                    have ⟨hunres_sub, hunres_eq⟩ := checkedSub_eq_ok hunres
                    have ⟨hnvb_sub, hnvb_eq⟩ := checkedSub_eq_ok hnvb
                    refine ⟨rfl, hnvb_eq, ?_⟩
                    dsimp only
                    omega

/-- Theorem 5.9: Any non-legacy SPL token program is rejected by all six token-aware instructions. -/
theorem non_legacy_spl_rejected
    (s : WorldState)
    (tp : TokenProgram)
    (hnot : tp ≠ .legacySpl) :
    (∀ owner pid mint vault lim bump,
      ∃ e, initializePolicy s owner pid mint vault lim tp bump = .error e) ∧
    (∀ caller mint amt,
      ∃ e, deposit s caller mint amt tp = .error e) ∧
    (∀ caller ag recip rmint glim bump,
      ∃ e, grantAgent s caller ag recip rmint tp glim bump = .error e) ∧
    (∀ caller ag pid mint recip amt rbump,
      ∃ e, directPay s caller ag pid mint recip amt tp rbump = .error e) ∧
    (∀ caller ag sid mint recip amt now,
      ∃ e, settleSession s caller ag sid mint recip amt now tp = .error e) ∧
    (∀ caller mint amt,
      ∃ e, withdrawUnreserved s caller mint amt tp = .error e) := by
  have hbne : (tp != .legacySpl) = true := bne_iff_ne.mpr hnot
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_⟩
  · intro owner pid mint vault lim bump
    unfold initializePolicy
    cases s.policy with
    | some _ => exact ⟨_, rfl⟩
    | none =>
        dsimp only
        by_cases h1 : (s.vaultBalance != 0 || !s.grants.isEmpty || !s.sessions.isEmpty || !s.receipts.isEmpty) = true
        · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
        · rw [ite_eq_right h1, ite_eq_left hbne]; exact ⟨_, rfl⟩
  · intro caller mint amt
    unfold deposit
    cases s.policy with
    | none => exact ⟨_, rfl⟩
    | some p =>
        dsimp only
        by_cases h1 : (caller != p.owner) = true
        · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
        · rw [ite_eq_right h1, ite_eq_left hbne]; exact ⟨_, rfl⟩
  · intro caller ag recip rmint glim bump
    unfold grantAgent
    cases s.policy with
    | none => exact ⟨_, rfl⟩
    | some p =>
        dsimp only
        by_cases h1 : (caller != p.owner) = true
        · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
        · rw [ite_eq_right h1, ite_eq_left hbne]; exact ⟨_, rfl⟩
  · intro caller ag pid mint recip amt rbump
    unfold directPay
    cases s.policy with
    | none => exact ⟨_, rfl⟩
    | some _ => dsimp only; rw [ite_eq_left hbne]; exact ⟨_, rfl⟩
  · intro caller ag sid mint recip amt now
    unfold settleSession
    cases s.policy with
    | none => exact ⟨_, rfl⟩
    | some _ => dsimp only; rw [ite_eq_left hbne]; exact ⟨_, rfl⟩
  · intro caller mint amt
    unfold withdrawUnreserved
    cases s.policy with
    | none => exact ⟨_, rfl⟩
    | some p =>
        dsimp only
        by_cases h1 : (caller != p.owner) = true
        · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
        · rw [ite_eq_right h1, ite_eq_left hbne]; exact ⟨_, rfl⟩

/-- Theorem 5.10: Any wrong mint (mint != policy.mint) is rejected by all five mint-checked
    instructions. -/
theorem wrong_mint_rejected
    (s : WorldState)
    (p : Policy)
    (mint : Pubkey)
    (hpol : s.policy = some p)
    (hwrong : mint ≠ p.mint) :
    (∀ caller amt tp,
      ∃ e, deposit s caller mint amt tp = .error e) ∧
    (∀ caller ag recip tp glim bump,
      ∃ e, grantAgent s caller ag recip mint tp glim bump = .error e) ∧
    (∀ caller ag pid recip amt tp rbump,
      ∃ e, directPay s caller ag pid mint recip amt tp rbump = .error e) ∧
    (∀ caller ag sid recip amt now tp,
      ∃ e, settleSession s caller ag sid mint recip amt now tp = .error e) ∧
    (∀ caller amt tp,
      ∃ e, withdrawUnreserved s caller mint amt tp = .error e) := by
  have hbne : (mint != p.mint) = true := bne_iff_ne.mpr hwrong
  refine ⟨?_, ?_, ?_, ?_, ?_⟩
  · intro caller amt tp
    unfold deposit
    rw [hpol]; dsimp only
    by_cases h1 : (caller != p.owner) = true
    · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
    · rw [ite_eq_right h1]
      by_cases h2 : (tp != .legacySpl) = true
      · rw [ite_eq_left h2]; exact ⟨_, rfl⟩
      · rw [ite_eq_right h2, ite_eq_left hbne]; exact ⟨_, rfl⟩
  · intro caller ag recip tp glim bump
    unfold grantAgent
    rw [hpol]; dsimp only
    by_cases h1 : (caller != p.owner) = true
    · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
    · rw [ite_eq_right h1]
      by_cases h2 : (tp != .legacySpl) = true
      · rw [ite_eq_left h2]; exact ⟨_, rfl⟩
      · rw [ite_eq_right h2, ite_eq_left hbne]; exact ⟨_, rfl⟩
  · intro caller ag pid recip amt tp rbump
    unfold directPay
    rw [hpol]; dsimp only
    by_cases h1 : (tp != .legacySpl) = true
    · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
    · rw [ite_eq_right h1, ite_eq_left hbne]; exact ⟨_, rfl⟩
  · intro caller ag sid recip amt now tp
    unfold settleSession
    rw [hpol]; dsimp only
    by_cases h1 : (tp != .legacySpl) = true
    · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
    · rw [ite_eq_right h1, ite_eq_left hbne]; exact ⟨_, rfl⟩
  · intro caller amt tp
    unfold withdrawUnreserved
    rw [hpol]; dsimp only
    by_cases h1 : (caller != p.owner) = true
    · rw [ite_eq_left h1]; exact ⟨_, rfl⟩
    · rw [ite_eq_right h1]
      by_cases h2 : (tp != .legacySpl) = true
      · rw [ite_eq_left h2]; exact ⟨_, rfl⟩
      · rw [ite_eq_right h2, ite_eq_left hbne]; exact ⟨_, rfl⟩

end SpendingAuthority
