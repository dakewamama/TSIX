import SpendingAuthority.Errors
import SpendingAuthority.State
import SpendingAuthority.Transitions

namespace SpendingAuthority.Eval

open SpendingAuthority

def errorToRustName : Error -> String
  | .policyAlreadyInitialized => "PolicyAlreadyInitialized"
  | .policyNotInitialized => "PolicyNotInitialized"
  | .invalidInitialState => "InvalidInitialState"
  | .unsupportedTokenProgram => "UnsupportedTokenProgram"
  | .invalidMint => "InvalidMint"
  | .invalidLimit => "InvalidLimit"
  | .invalidAmount => "InvalidAmount"
  | .invalidBump => "InvalidBump"
  | .invalidIdentifier => "InvalidIdentifier"
  | .unauthorized => "Unauthorized"
  | .invalidRecipient => "InvalidRecipient"
  | .grantAlreadyExists => "GrantAlreadyExists"
  | .grantNotFound => "GrantNotFound"
  | .grantInactive => "GrantInactive"
  | .paymentIdAlreadyUsed => "PaymentIdAlreadyUsed"
  | .sessionIdAlreadyUsed => "SessionIdAlreadyUsed"
  | .sessionNotFound => "SessionNotFound"
  | .sessionNotOpen => "SessionNotOpen"
  | .invalidExpiry => "InvalidExpiry"
  | .sessionExpired => "SessionExpired"
  | .exceedsSessionMaximum => "ExceedsSessionMaximum"
  | .orgLimitExceeded => "OrgLimitExceeded"
  | .grantLimitExceeded => "GrantLimitExceeded"
  | .insufficientUnreservedLiquidity => "InsufficientUnreservedLiquidity"
  | .arithmeticOverflow => "ArithmeticOverflow"

def formatSummary (s : WorldState) : String :=
  let (hasPolicy, pLimit, pSpent, pRes) :=
    match s.policy with
    | none => (0, 0, 0, 0)
    | some p => (1, p.lifetimeLimit, p.spent, p.reserved)
  let grantsCount := s.grants.length
  let activeGrants := s.grants.foldl (fun acc g => if g.active then acc + 1 else acc) 0
  let gSpent := sumGrantSpent s.grants
  let gRes := sumGrantReserved s.grants
  let sessionsCount := s.sessions.length
  let openSess := s.sessions.foldl (fun acc sess => if sess.status == .Open then acc + 1 else acc) 0
  let settledSess := s.sessions.foldl (fun acc sess => if sess.status == .Settled then acc + 1 else acc) 0
  let closedSess := s.sessions.foldl (fun acc sess => if sess.status == .Closed then acc + 1 else acc) 0
  let settledSum := s.sessions.foldl (fun acc sess => acc + sess.settledAmount) 0
  let openMaxSum := s.sessions.foldl (fun acc sess => if sess.status == .Open then acc + sess.maximum else acc) 0
  let receiptsCount := s.receipts.length
  let receiptSum := s.receipts.foldl (fun acc r => acc + r.amount) 0
  s!"OK hasPolicy={hasPolicy} vault={s.vaultBalance} pLimit={pLimit} pSpent={pSpent} pRes={pRes} grants={grantsCount} activeGrants={activeGrants} gSpent={gSpent} gRes={gRes} sessions={sessionsCount} openSess={openSess} settledSess={settledSess} closedSess={closedSess} settledSum={settledSum} openMaxSum={openMaxSum} receipts={receiptsCount} receiptSum={receiptSum}"

def parseTokenProgram (tok : String) : Option TokenProgram :=
  if tok == "LEGACY" then
    some .legacySpl
  else if tok == "TOKEN2022" then
    some .token2022
  else
    match tok.splitOn ":" with
    | ["OTHER", idStr] =>
      match idStr.toNat? with
      | some id => some (.other id)
      | none => none
    | _ => none

def parseInstruction (tokens : List String) : Except String Instruction :=
  match tokens with
  | ["INIT", ownerS, policyIdS, mintS, vaultS, limitS, tpS, bumpS] =>
    match ownerS.toNat?, policyIdS.toNat?, mintS.toNat?, vaultS.toNat?,
          limitS.toNat?, parseTokenProgram tpS, bumpS.toNat? with
    | some owner, some pid, some mint, some vault, some lim, some tp, some bump =>
      .ok (.initializePolicy owner pid mint vault lim tp bump)
    | _, _, _, _, _, _, _ => .error "invalid INIT args"
  | ["DEPOSIT", callerS, mintS, amtS, tpS] =>
    match callerS.toNat?, mintS.toNat?, amtS.toNat?, parseTokenProgram tpS with
    | some caller, some mint, some amt, some tp =>
      .ok (.deposit caller mint amt tp)
    | _, _, _, _ => .error "invalid DEPOSIT args"
  | ["GRANT", callerS, agentS, recipS, rmintS, tpS, limS, bumpS] =>
    match callerS.toNat?, agentS.toNat?, recipS.toNat?, rmintS.toNat?,
          parseTokenProgram tpS, limS.toNat?, bumpS.toNat? with
    | some caller, some agent, some recip, some rmint, some tp, some lim, some bump =>
      .ok (.grantAgent caller agent recip rmint tp lim bump)
    | _, _, _, _, _, _, _ => .error "invalid GRANT args"
  | ["DIRECT_PAY", callerS, agentS, pidS, recipS, mintS, amtS, tpS, bumpS] =>
    match callerS.toNat?, agentS.toNat?, pidS.toNat?, recipS.toNat?, mintS.toNat?,
          amtS.toNat?, parseTokenProgram tpS, bumpS.toNat? with
    | some caller, some agent, some pid, some recip, some mint, some amt, some tp, some bump =>
      .ok (.directPay caller agent pid mint recip amt tp bump)
    | _, _, _, _, _, _, _, _ => .error "invalid DIRECT_PAY args"
  | ["RESERVE", callerS, agentS, sidS, maxS, expS, nowS, bumpS] =>
    match callerS.toNat?, agentS.toNat?, sidS.toNat?, maxS.toNat?,
          expS.toInt?, nowS.toInt?, bumpS.toNat? with
    | some caller, some agent, some sid, some max, some exp, some now, some bump =>
      .ok (.reserveSession caller agent sid max exp now bump)
    | _, _, _, _, _, _, _ => .error "invalid RESERVE args"
  | ["SETTLE", callerS, agentS, sidS, recipS, mintS, amtS, nowS, tpS] =>
    match callerS.toNat?, agentS.toNat?, sidS.toNat?, recipS.toNat?, mintS.toNat?,
          amtS.toNat?, nowS.toInt?, parseTokenProgram tpS with
    | some caller, some agent, some sid, some recip, some mint, some amt, some now, some tp =>
      .ok (.settleSession caller agent sid mint recip amt now tp)
    | _, _, _, _, _, _, _, _ => .error "invalid SETTLE args"
  | ["REVOKE", callerS, agentS] =>
    match callerS.toNat?, agentS.toNat? with
    | some caller, some agent => .ok (.revokeAgent caller agent)
    | _, _ => .error "invalid REVOKE args"
  | ["CLOSE", callerS, agentS, sidS, nowS] =>
    match callerS.toNat?, agentS.toNat?, sidS.toNat?, nowS.toInt? with
    | some caller, some agent, some sid, some now =>
      .ok (.closeSession caller agent sid now)
    | _, _, _, _ => .error "invalid CLOSE args"
  | ["WITHDRAW", callerS, mintS, amtS, tpS] =>
    match callerS.toNat?, mintS.toNat?, amtS.toNat?, parseTokenProgram tpS with
    | some caller, some mint, some amt, some tp =>
      .ok (.withdrawUnreserved caller mint amt tp)
    | _, _, _, _ => .error "invalid WITHDRAW args"
  | ["STRAY", amtS] =>
    match amtS.toNat? with
    | some amt => .ok (.strayDeposit amt)
    | none => .error "invalid STRAY args"
  | _ => .error "unknown command"

def splitTokens (line : String) : List String :=
  let cleaned := String.ofList (line.toList.filter fun c => c != '\r' && c != '\n')
  (cleaned.splitOn " ").filter (fun t => !t.isEmpty)

partial def loop (stdin stdout : IO.FS.Stream) (state : WorldState) : IO Unit := do
  let line ← stdin.getLine
  if line.isEmpty then
    return ()
  let tokens := splitTokens line
  if tokens.isEmpty then
    loop stdin stdout state
  else if tokens == ["RESET"] then
    let next := WorldState.empty
    stdout.putStrLn (formatSummary next)
    stdout.flush
    loop stdin stdout next
  else
    match parseInstruction tokens with
    | .error msg =>
      stdout.putStrLn s!"PARSE_ERR {msg}"
      stdout.flush
      loop stdin stdout state
    | .ok ix =>
      match step state ix with
      | .ok next =>
        stdout.putStrLn (formatSummary next)
        stdout.flush
        loop stdin stdout next
      | .error err =>
        stdout.putStrLn s!"ERR {errorToRustName err}"
        stdout.flush
        loop stdin stdout state

end SpendingAuthority.Eval

def main : IO Unit := do
  let stdin ← IO.getStdin
  let stdout ← IO.getStdout
  SpendingAuthority.Eval.loop stdin stdout SpendingAuthority.WorldState.empty
