import SpendingAuthority.Errors
import SpendingAuthority.State
import SpendingAuthority.Transitions
import SpendingAuthority.Invariants
import SpendingAuthority.Proofs

namespace SpendingAuthority

private def wOwner : Pubkey := 1
private def wPolicyId : PolicyId := 42
private def wMint : Pubkey := 100
private def wVault : Pubkey := 200
private def wAgent1 : Pubkey := 10
private def wRecip1 : Pubkey := 301
private def wAgent2 : Pubkey := 20
private def wRecip2 : Pubkey := 302
private def wBystander : Pubkey := 99

private def wPolicyKey : PolicyKey :=
  { owner := wOwner, policyId := wPolicyId }

private def wGrantKey1 : GrantKey :=
  { policy := wPolicyKey, agent := wAgent1 }

private def wGrantKey2 : GrantKey :=
  { policy := wPolicyKey, agent := wAgent2 }

private def wIx1 : Instruction :=
  .initializePolicy wOwner wPolicyId wMint wVault 1000 .legacySpl 254

private def wIx2 : Instruction :=
  .deposit wOwner wMint 700 .legacySpl

private def wIx3 : Instruction :=
  .grantAgent wOwner wAgent1 wRecip1 wMint .legacySpl 600 253

private def wIx4 : Instruction :=
  .directPay wAgent1 wAgent1 1 wMint wRecip1 150 .legacySpl 251

private def wIx5 : Instruction :=
  .reserveSession wAgent1 wAgent1 101 250 200 100 250

private def wIx6 : Instruction :=
  .revokeAgent wOwner wAgent1

private def wIx7 : Instruction :=
  .settleSession wAgent1 wAgent1 101 wMint wRecip1 180 199 .legacySpl

private def wIx8 : Instruction :=
  .grantAgent wOwner wAgent2 wRecip2 wMint .legacySpl 500 252

private def wIx9 : Instruction :=
  .reserveSession wAgent2 wAgent2 201 300 300 200 249

private def wIx10 : Instruction :=
  .closeSession wBystander wAgent2 201 300

private def wIx11 : Instruction :=
  .strayDeposit 130

private def wIx12 : Instruction :=
  .withdrawUnreserved wOwner wMint 200 .legacySpl

/-- Concrete end-to-end trace exercising all 10 transitions:
    initializePolicy -> deposit -> grantAgent(1) -> directPay(1) -> reserveSession(s1) ->
    revokeAgent(1) -> settleSession(s1, partial capture) -> grantAgent(2) ->
    reserveSession(s2) -> closeSession(s2, at exact expiry by bystander) ->
    strayDeposit -> withdrawUnreserved. -/
def witnessTrace : List Instruction :=
  [ wIx1, wIx2, wIx3, wIx4, wIx5, wIx6, wIx7, wIx8, wIx9, wIx10, wIx11, wIx12 ]

private def wPolicyInit : Policy :=
  { owner := wOwner
    policyId := wPolicyId
    mint := wMint
    vault := wVault
    lifetimeLimit := 1000
    spent := 0
    reserved := 0
    version := POLICY_VERSION
    bump := 254 }

private def wGrant1Init : Grant :=
  { policy := wPolicyKey
    agent := wAgent1
    recipientTokenAccount := wRecip1
    lifetimeLimit := 600
    spent := 0
    reserved := 0
    active := true
    bump := 253 }

private def wGrant2Init : Grant :=
  { policy := wPolicyKey
    agent := wAgent2
    recipientTokenAccount := wRecip2
    lifetimeLimit := 500
    spent := 0
    reserved := 0
    active := true
    bump := 252 }

private def wReceipt1 : PaymentReceipt :=
  { grant := wGrantKey1
    paymentId := 1
    recipientTokenAccount := wRecip1
    amount := 150
    bump := 251 }

private def wSession1Open : Session :=
  { grant := wGrantKey1
    sessionId := 101
    maximum := 250
    settledAmount := 0
    expiresAt := 200
    status := .Open
    bump := 250 }

private def wSession1Settled : Session :=
  { wSession1Open with settledAmount := 180, status := .Settled }

private def wSession2Open : Session :=
  { grant := wGrantKey2
    sessionId := 201
    maximum := 300
    settledAmount := 0
    expiresAt := 300
    status := .Open
    bump := 249 }

private def wSession2Closed : Session :=
  { wSession2Open with status := .Closed }

private def wS1 : WorldState :=
  { WorldState.empty with policy := some wPolicyInit }

private def wS2 : WorldState :=
  { wS1 with vaultBalance := 700 }

private def wS3 : WorldState :=
  { wS2 with grants := [wGrant1Init] }

private def wS4 : WorldState :=
  { policy := some { wPolicyInit with spent := 150 }
    vaultBalance := 550
    grants := [{ wGrant1Init with spent := 150 }]
    sessions := []
    receipts := [wReceipt1] }

private def wS5 : WorldState :=
  { policy := some { wPolicyInit with spent := 150, reserved := 250 }
    vaultBalance := 550
    grants := [{ wGrant1Init with spent := 150, reserved := 250 }]
    sessions := [wSession1Open]
    receipts := [wReceipt1] }

private def wS6 : WorldState :=
  { wS5 with grants := [{ wGrant1Init with spent := 150, reserved := 250, active := false }] }

private def wS7 : WorldState :=
  { policy := some { wPolicyInit with spent := 330, reserved := 0 }
    vaultBalance := 370
    grants := [{ wGrant1Init with spent := 330, reserved := 0, active := false }]
    sessions := [wSession1Settled]
    receipts := [wReceipt1] }

private def wS8 : WorldState :=
  { wS7 with grants := [wGrant2Init, { wGrant1Init with spent := 330, reserved := 0, active := false }] }

private def wS9 : WorldState :=
  { policy := some { wPolicyInit with spent := 330, reserved := 300 }
    vaultBalance := 370
    grants :=
      [ { wGrant2Init with reserved := 300 }
      , { wGrant1Init with spent := 330, reserved := 0, active := false } ]
    sessions := [wSession2Open, wSession1Settled]
    receipts := [wReceipt1] }

private def wS10 : WorldState :=
  { policy := some { wPolicyInit with spent := 330, reserved := 0 }
    vaultBalance := 370
    grants :=
      [ wGrant2Init
      , { wGrant1Init with spent := 330, reserved := 0, active := false } ]
    sessions := [wSession2Closed, wSession1Settled]
    receipts := [wReceipt1] }

private def wS11 : WorldState :=
  { wS10 with vaultBalance := 500 }

def witnessFinalPolicy : Policy :=
  { wPolicyInit with spent := 330, reserved := 0 }

def witnessFinalState : WorldState :=
  { wS11 with vaultBalance := 300 }

private theorem wStep1 : step WorldState.empty wIx1 = .ok wS1 := rfl
private theorem wStep2 : step wS1 wIx2 = .ok wS2 := rfl
private theorem wStep3 : step wS2 wIx3 = .ok wS3 := rfl
private theorem wStep4 : step wS3 wIx4 = .ok wS4 := rfl
private theorem wStep5 : step wS4 wIx5 = .ok wS5 := rfl
private theorem wStep6 : step wS5 wIx6 = .ok wS6 := rfl
private theorem wStep7 : step wS6 wIx7 = .ok wS7 := rfl
private theorem wStep8 : step wS7 wIx8 = .ok wS8 := rfl
private theorem wStep9 : step wS8 wIx9 = .ok wS9 := by
  unfold step reserveSession
  simp [wS8, wS7, wS9, wIx9, wGrant2Init, wGrant1Init, wPolicyInit, wSession2Open,
    wSession1Settled, wSession1Open, wPolicyKey, wGrantKey1, wGrantKey2, wOwner, wPolicyId,
    wMint, wVault, wAgent1, wRecip1, wAgent2, wRecip2, findGrant, findSession, updateGrant,
    checkedAdd, checkedSub, Grant.key, Policy.key, Session.key, U64_MAX, U8_MAX, POLICY_VERSION]
private theorem wStep10 : step wS9 wIx10 = .ok wS10 := rfl
private theorem wStep11 : step wS10 wIx11 = .ok wS11 := rfl
private theorem wStep12 : step wS11 wIx12 = .ok witnessFinalState := rfl

/-- Non-vacuity witness theorem: the full 12-step lifecycle across all 10 transitions succeeds
    from WorldState.empty, produces the exact expected terminal accounting state, and satisfies
    WellFormed via trace_preserves_wellFormed. -/
theorem lifecycle_trace_non_vacuous :
    ∃ finalState,
      execTrace WorldState.empty witnessTrace = .ok finalState ∧
      WellFormed finalState ∧
      finalState.vaultBalance = 300 ∧
      finalState.policy = some witnessFinalPolicy := by
  have hexec : execTrace WorldState.empty witnessTrace = .ok witnessFinalState := by
    simp only [witnessTrace, execTrace, wStep1, wStep2, wStep3, wStep4, wStep5, wStep6,
      wStep7, wStep8, wStep9, wStep10, wStep11, wStep12]
  exact
    ⟨ witnessFinalState
    , hexec
    , trace_preserves_wellFormed WorldState.empty witnessFinalState witnessTrace
        initialState_wellFormed hexec
    , rfl
    , rfl ⟩

end SpendingAuthority
