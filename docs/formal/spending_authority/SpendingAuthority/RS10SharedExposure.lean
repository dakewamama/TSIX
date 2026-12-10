import SpendingAuthority.Errors
import SpendingAuthority.State
import SpendingAuthority.Transitions
import SpendingAuthority.Invariants
import SpendingAuthority.Proofs

namespace SpendingAuthority

/-!
  RS-10 Shared Exposure Proofs and Swig Monotonic Counterexample.

  Models the exact Issue #42 (RS-10) workload:
  - 100-unit shared budget and 100-unit funded vault/ATA
  - 60-unit direct payment
  - 50-unit metered session reservation
  - Reversed execution order
  - Session settling at 30 (releasing 20 unused ceiling) followed by a 60-unit direct payment

  Also defines a faithful minimal model of Swig 3.0.0 TokenLimit paired with
  Payment Channels v1 (RS-01, RS-03, AC-03) where `withdrawPayer` refunds
  `deposit - settled` to the Swig ATA without crediting back Swig's monotonic
  `TokenLimit` counter, proving the exact refusal asymmetry on Scenario 3.
-/

private def rsOwner : Pubkey := 1
private def rsPolicyId : PolicyId := 10
private def rsMint : Pubkey := 100
private def rsVault : Pubkey := 200
private def rsAgent : Pubkey := 10
private def rsRecip : Pubkey := 301

private def rsPolicyKey : PolicyKey :=
  { owner := rsOwner, policyId := rsPolicyId }

private def rsGrantKey : GrantKey :=
  { policy := rsPolicyKey, agent := rsAgent }

private def rsIxInit : Instruction :=
  .initializePolicy rsOwner rsPolicyId rsMint rsVault 100 .legacySpl 254

private def rsIxDeposit : Instruction :=
  .deposit rsOwner rsMint 100 .legacySpl

private def rsIxGrant : Instruction :=
  .grantAgent rsOwner rsAgent rsRecip rsMint .legacySpl 100 253

private def rsIxDirect60 : Instruction :=
  .directPay rsAgent rsAgent 1 rsMint rsRecip 60 .legacySpl 251

private def rsIxReserve50 : Instruction :=
  .reserveSession rsAgent rsAgent 1 50 200 100 250

private def rsIxSettle30 : Instruction :=
  .settleSession rsAgent rsAgent 1 rsMint rsRecip 30 150 .legacySpl

/-- Atomic transaction semantics: commit on `.ok`, roll back (leave state unchanged) on `.error`. -/
def applyOrRollback (s : WorldState) (ix : Instruction) : WorldState :=
  match step s ix with
  | .ok s' => s'
  | .error _ => s

private def rsSetupTrace : List Instruction :=
  [ rsIxInit, rsIxDeposit, rsIxGrant ]

private def rsPolicyBase : Policy :=
  { owner := rsOwner
    policyId := rsPolicyId
    mint := rsMint
    vault := rsVault
    lifetimeLimit := 100
    spent := 0
    reserved := 0
    version := POLICY_VERSION
    bump := 254 }

private def rsGrantBase : Grant :=
  { policy := rsPolicyKey
    agent := rsAgent
    recipientTokenAccount := rsRecip
    lifetimeLimit := 100
    spent := 0
    reserved := 0
    active := true
    bump := 253 }

private def rsReceipt60 : PaymentReceipt :=
  { grant := rsGrantKey
    paymentId := 1
    recipientTokenAccount := rsRecip
    amount := 60
    bump := 251 }

private def rsSession50Open : Session :=
  { grant := rsGrantKey
    sessionId := 1
    maximum := 50
    settledAmount := 0
    expiresAt := 200
    status := .Open
    bump := 250 }

private def rsSession50Settled30 : Session :=
  { rsSession50Open with settledAmount := 30, status := .Settled }

private def rsSInit : WorldState :=
  { WorldState.empty with policy := some rsPolicyBase }

private def rsSDeposit : WorldState :=
  { rsSInit with vaultBalance := 100 }

/-- Shared RS-10 initial operating state: 100 org limit, 100 vault balance, 100 active grant. -/
def rs10BaseState : WorldState :=
  { rsSDeposit with grants := [rsGrantBase] }

/-- State after 60-unit direct payment from rs10BaseState. -/
def rs10AfterDirect60 : WorldState :=
  { policy := some { rsPolicyBase with spent := 60 }
    vaultBalance := 40
    grants := [{ rsGrantBase with spent := 60 }]
    sessions := []
    receipts := [rsReceipt60] }

/-- State after 50-unit session reservation from rs10BaseState. -/
def rs10AfterReserve50 : WorldState :=
  { policy := some { rsPolicyBase with reserved := 50 }
    vaultBalance := 100
    grants := [{ rsGrantBase with reserved := 50 }]
    sessions := [rsSession50Open]
    receipts := [] }

/-- State after 50-unit session settles at 30 (releasing 20 unused ceiling). -/
def rs10AfterSettle30 : WorldState :=
  { policy := some { rsPolicyBase with spent := 30, reserved := 0 }
    vaultBalance := 70
    grants := [{ rsGrantBase with spent := 30, reserved := 0 }]
    sessions := [rsSession50Settled30]
    receipts := [] }

/-- Final Scenario 3 state: 30 settled session + 60 direct payment = 90 spent, 0 reserved, 10 vault. -/
def rs10Scenario3FinalPolicy : Policy :=
  { rsPolicyBase with spent := 90, reserved := 0 }

def rs10Scenario3FinalState : WorldState :=
  { policy := some rs10Scenario3FinalPolicy
    vaultBalance := 10
    grants := [{ rsGrantBase with spent := 90, reserved := 0 }]
    sessions := [rsSession50Settled30]
    receipts := [rsReceipt60] }

private theorem rsStepInit : step WorldState.empty rsIxInit = .ok rsSInit := rfl
private theorem rsStepDeposit : step rsSInit rsIxDeposit = .ok rsSDeposit := rfl
private theorem rsStepGrant : step rsSDeposit rsIxGrant = .ok rs10BaseState := rfl

private theorem rsSetupExec : execTrace WorldState.empty rsSetupTrace = .ok rs10BaseState := by
  simp only [rsSetupTrace, execTrace, rsStepInit, rsStepDeposit, rsStepGrant]

private theorem rsBaseWellFormed : WellFormed rs10BaseState :=
  trace_preserves_wellFormed WorldState.empty rs10BaseState rsSetupTrace
    initialState_wellFormed rsSetupExec

private theorem rsStepDirect60 : step rs10BaseState rsIxDirect60 = .ok rs10AfterDirect60 := rfl

private theorem rsStepReserve50Refused :
    step rs10AfterDirect60 rsIxReserve50 = .error .orgLimitExceeded := rfl

private theorem rsStepReserve50 : step rs10BaseState rsIxReserve50 = .ok rs10AfterReserve50 := rfl

private theorem rsStepDirect60Refused :
    step rs10AfterReserve50 rsIxDirect60 = .error .orgLimitExceeded := rfl

private theorem rsStepSettle30 :
    step rs10AfterReserve50 rsIxSettle30 = .ok rs10AfterSettle30 := rfl

private theorem rsStepDirect60AfterSettle :
    step rs10AfterSettle30 rsIxDirect60 = .ok rs10Scenario3FinalState := rfl

/-- RS-10 Scenario 1: under a 100-unit shared budget, a 60-unit directPay succeeds and a
    subsequent 50-unit reserveSession fails with orgLimitExceeded, leaving state unchanged
    and WellFormed. -/
theorem rs10_scenario1_direct_then_reserve_refused :
    ∃ s1,
      execTrace WorldState.empty (rsSetupTrace ++ [rsIxDirect60]) = .ok s1 ∧
      step s1 rsIxReserve50 = .error .orgLimitExceeded ∧
      applyOrRollback s1 rsIxReserve50 = s1 ∧
      WellFormed s1 ∧
      s1.policy = some { rsPolicyBase with spent := 60, reserved := 0 } ∧
      s1.vaultBalance = 40 := by
  have hexec :
      execTrace WorldState.empty (rsSetupTrace ++ [rsIxDirect60]) = .ok rs10AfterDirect60 := by
    simp only [rsSetupTrace, List.cons_append, List.nil_append, execTrace,
      rsStepInit, rsStepDeposit, rsStepGrant, rsStepDirect60]
  have hwf : WellFormed rs10AfterDirect60 :=
    trace_preserves_wellFormed WorldState.empty rs10AfterDirect60
      (rsSetupTrace ++ [rsIxDirect60]) initialState_wellFormed hexec
  have hkeep : applyOrRollback rs10AfterDirect60 rsIxReserve50 = rs10AfterDirect60 := by
    simp only [applyOrRollback, rsStepReserve50Refused]
  exact ⟨rs10AfterDirect60, hexec, rsStepReserve50Refused, hkeep, hwf, rfl, rfl⟩

/-- RS-10 Scenario 2: reversed order. Under a 100-unit shared budget, a 50-unit reserveSession
    succeeds and a subsequent 60-unit directPay fails with orgLimitExceeded, leaving state
    unchanged and WellFormed. -/
theorem rs10_scenario2_reserve_then_direct_refused :
    ∃ s1,
      execTrace WorldState.empty (rsSetupTrace ++ [rsIxReserve50]) = .ok s1 ∧
      step s1 rsIxDirect60 = .error .orgLimitExceeded ∧
      applyOrRollback s1 rsIxDirect60 = s1 ∧
      WellFormed s1 ∧
      s1.policy = some { rsPolicyBase with spent := 0, reserved := 50 } ∧
      s1.vaultBalance = 100 := by
  have hexec :
      execTrace WorldState.empty (rsSetupTrace ++ [rsIxReserve50]) = .ok rs10AfterReserve50 := by
    simp only [rsSetupTrace, List.cons_append, List.nil_append, execTrace,
      rsStepInit, rsStepDeposit, rsStepGrant, rsStepReserve50]
  have hwf : WellFormed rs10AfterReserve50 :=
    trace_preserves_wellFormed WorldState.empty rs10AfterReserve50
      (rsSetupTrace ++ [rsIxReserve50]) initialState_wellFormed hexec
  have hkeep : applyOrRollback rs10AfterReserve50 rsIxDirect60 = rs10AfterReserve50 := by
    simp only [applyOrRollback, rsStepDirect60Refused]
  exact ⟨rs10AfterReserve50, hexec, rsStepDirect60Refused, hkeep, hwf, rfl, rfl⟩

/-- RS-10 Scenario 3: a 50-unit session settling at 30 releases 20 back to the shared budget,
    allowing a subsequent 60-unit directPay to succeed with spent = 90, reserved = 0, and
    vaultBalance = 10 while preserving WellFormed. -/
theorem rs10_scenario3_partial_settle_releases_budget :
    ∃ sFinal,
      execTrace WorldState.empty
        (rsSetupTrace ++ [rsIxReserve50, rsIxSettle30, rsIxDirect60]) = .ok sFinal ∧
      WellFormed sFinal ∧
      sFinal.policy = some rs10Scenario3FinalPolicy ∧
      rs10Scenario3FinalPolicy.spent = 90 ∧
      rs10Scenario3FinalPolicy.reserved = 0 ∧
      sFinal.vaultBalance = 10 := by
  have hexec :
      execTrace WorldState.empty
        (rsSetupTrace ++ [rsIxReserve50, rsIxSettle30, rsIxDirect60]) =
        .ok rs10Scenario3FinalState := by
    simp only [rsSetupTrace, List.cons_append, List.nil_append, execTrace,
      rsStepInit, rsStepDeposit, rsStepGrant, rsStepReserve50, rsStepSettle30,
      rsStepDirect60AfterSettle]
  have hwf : WellFormed rs10Scenario3FinalState :=
    trace_preserves_wellFormed WorldState.empty rs10Scenario3FinalState
      (rsSetupTrace ++ [rsIxReserve50, rsIxSettle30, rsIxDirect60])
      initialState_wellFormed hexec
  exact ⟨rs10Scenario3FinalState, hexec, hwf, rfl, rfl, rfl, rfl⟩

/-!
  Faithful minimal model of Swig 3.0.0 TokenLimit + Payment Channels v1 (RS-01, RS-03, AC-03).

  In Swig 3.0.0 (`SignV2` + `TokenLimit`), every outbound SPL transfer decrements
  `tokenLimitRemaining` monotonically and fails with custom error 3011 (`tokenLimitExceeded`)
  whenever `amount > tokenLimitRemaining`. Opening a Payment Channel transfers `deposit` from
  the Swig wallet ATA into channel escrow through Swig (`SignV2`), decrementing both `ataBalance`
  and `tokenLimitRemaining`. When the channel later seals at `settled <= deposit` and executes
  `withdrawPayer`, Payment Channels transfers `deposit - settled` back to the Swig wallet ATA
  via SPL Token without calling Swig, so `ataBalance` increases while `tokenLimitRemaining`
  stays unchanged.
-/

inductive SwigError where
  | tokenLimitExceeded
  | insufficientAtaBalance
  | channelAlreadyOpen
  | channelNotOpen
  | exceedsChannelDeposit
  | channelNotSealed
  | payerAlreadyWithdrawn
  deriving DecidableEq, Repr

structure SwigChannelState where
  ataBalance : Nat
  tokenLimitRemaining : Nat
  channelOpen : Bool
  channelSealed : Bool
  payerWithdrawn : Bool
  channelDeposit : Nat
  channelSettled : Nat
  deriving DecidableEq, Repr

def swigInitialRS10 : SwigChannelState :=
  { ataBalance := 100
    tokenLimitRemaining := 100
    channelOpen := false
    channelSealed := false
    payerWithdrawn := false
    channelDeposit := 0
    channelSettled := 0 }

def swigOpenChannel (s : SwigChannelState) (deposit : Nat) :
    Except SwigError SwigChannelState :=
  if s.channelOpen || s.channelSealed then
    .error .channelAlreadyOpen
  else if deposit > s.tokenLimitRemaining then
    .error .tokenLimitExceeded
  else if deposit > s.ataBalance then
    .error .insufficientAtaBalance
  else
    .ok
      { s with
        ataBalance := s.ataBalance - deposit
        tokenLimitRemaining := s.tokenLimitRemaining - deposit
        channelOpen := true
        channelDeposit := deposit
        channelSettled := 0 }

def swigSettleAndSeal (s : SwigChannelState) (settled : Nat) :
    Except SwigError SwigChannelState :=
  if !s.channelOpen then
    .error .channelNotOpen
  else if settled > s.channelDeposit then
    .error .exceedsChannelDeposit
  else
    .ok
      { s with
        channelOpen := false
        channelSealed := true
        channelSettled := settled }

/-- Payment Channels `withdrawPayer`: refunds `channelDeposit - channelSettled` to the Swig ATA
    without crediting back Swig's monotonic `tokenLimitRemaining`. -/
def swigWithdrawPayer (s : SwigChannelState) :
    Except SwigError SwigChannelState :=
  if !s.channelSealed then
    .error .channelNotSealed
  else if s.payerWithdrawn then
    .error .payerAlreadyWithdrawn
  else
    let refund := s.channelDeposit - s.channelSettled
    .ok
      { s with
        ataBalance := s.ataBalance + refund
        payerWithdrawn := true }

def swigDirectTransfer (s : SwigChannelState) (amount : Nat) :
    Except SwigError SwigChannelState :=
  if amount > s.tokenLimitRemaining then
    .error .tokenLimitExceeded
  else if amount > s.ataBalance then
    .error .insufficientAtaBalance
  else
    .ok
      { s with
        ataBalance := s.ataBalance - amount
        tokenLimitRemaining := s.tokenLimitRemaining - amount }

private def swigAfterOpen50 : SwigChannelState :=
  { swigInitialRS10 with
    ataBalance := 50
    tokenLimitRemaining := 50
    channelOpen := true
    channelDeposit := 50 }

private def swigAfterSeal30 : SwigChannelState :=
  { swigAfterOpen50 with
    channelOpen := false
    channelSealed := true
    channelSettled := 30 }

def swigAfterWithdraw20 : SwigChannelState :=
  { swigAfterSeal30 with
    ataBalance := 70
    payerWithdrawn := true }

/-- Swig monotonic TokenLimit counterexample on RS-10 Scenario 3: after opening a 50-unit channel,
    settling at 30, and refunding 20 via withdrawPayer, the Swig ATA holds 70 units (>= 60), yet
    a 60-unit direct payment is rejected with tokenLimitExceeded because tokenLimitRemaining stayed
    at 50. -/
theorem swig_monotonic_limit_burns_unspent_refund :
    ∃ sOpen sSealed sRefunded,
      swigOpenChannel swigInitialRS10 50 = .ok sOpen ∧
      swigSettleAndSeal sOpen 30 = .ok sSealed ∧
      swigWithdrawPayer sSealed = .ok sRefunded ∧
      sRefunded.ataBalance = 70 ∧
      sRefunded.tokenLimitRemaining = 50 ∧
      60 ≤ sRefunded.ataBalance ∧
      swigDirectTransfer sRefunded 60 = .error .tokenLimitExceeded := by
  exact ⟨swigAfterOpen50, swigAfterSeal30, swigAfterWithdraw20,
    rfl, rfl, rfl, rfl, rfl, by decide, rfl⟩

/-- Strict dominance on RS-10: on the identical 100-budget / 100-funded workload, Spending
    Authority enforces both over-budget refusals (Scenarios 1 and 2) AND succeeds on Scenario 3
    after partial settlement releases 20 units (spent = 90, reserved = 0, vaultBalance = 10,
    WellFormed), whereas Swig's monotonic TokenLimit rejects the identical 60-unit direct payment
    with tokenLimitExceeded despite 70 units remaining in the ATA. -/
theorem spending_authority_strictly_dominates_swig_on_rs10 :
    (∃ s1,
      execTrace WorldState.empty (rsSetupTrace ++ [rsIxDirect60]) = .ok s1 ∧
      step s1 rsIxReserve50 = .error .orgLimitExceeded ∧
      WellFormed s1) ∧
    (∃ s2,
      execTrace WorldState.empty (rsSetupTrace ++ [rsIxReserve50]) = .ok s2 ∧
      step s2 rsIxDirect60 = .error .orgLimitExceeded ∧
      WellFormed s2) ∧
    (∃ sFinal,
      execTrace WorldState.empty
        (rsSetupTrace ++ [rsIxReserve50, rsIxSettle30, rsIxDirect60]) = .ok sFinal ∧
      WellFormed sFinal ∧
      sFinal.policy = some rs10Scenario3FinalPolicy ∧
      sFinal.vaultBalance = 10) ∧
    (∃ sOpen sSealed sRefunded,
      swigOpenChannel swigInitialRS10 50 = .ok sOpen ∧
      swigSettleAndSeal sOpen 30 = .ok sSealed ∧
      swigWithdrawPayer sSealed = .ok sRefunded ∧
      sRefunded.ataBalance = 70 ∧
      sRefunded.tokenLimitRemaining = 50 ∧
      swigDirectTransfer sRefunded 60 = .error .tokenLimitExceeded) := by
  rcases rs10_scenario1_direct_then_reserve_refused with ⟨s1, h1e, h1r, _, h1w, _, _⟩
  rcases rs10_scenario2_reserve_then_direct_refused with ⟨s2, h2e, h2r, _, h2w, _, _⟩
  rcases rs10_scenario3_partial_settle_releases_budget with ⟨sf, h3e, h3w, h3p, _, _, h3v⟩
  rcases swig_monotonic_limit_burns_unspent_refund with
    ⟨so, ss, sr, hso, hss, hsr, hata, hlim, _, herr⟩
  exact
    ⟨ ⟨s1, h1e, h1r, h1w⟩
    , ⟨s2, h2e, h2r, h2w⟩
    , ⟨sf, h3e, h3w, h3p, h3v⟩
    , ⟨so, ss, sr, hso, hss, hsr, hata, hlim, herr⟩ ⟩

end SpendingAuthority
