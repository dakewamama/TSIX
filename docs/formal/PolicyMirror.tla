---- MODULE PolicyMirror ----
EXTENDS Naturals, Sequences

CONSTANTS MaxSlot, MaxLag
VARIABLES history, watermark, mirror, pending, result

vars == <<history, watermark, mirror, pending, result>>
Tip == Len(history)
Policies == {"active", "revoked", "closed"}
Snapshot(slot, policy) == [slot |-> slot, policy |-> policy]
Read(kind, snapshot, observed) == [kind |-> kind, snapshot |-> snapshot, watermark |-> observed]
Empty == Snapshot(0, "missing")
Missing == Read("none", Empty, 0)
Fresh == mirror.slot > 0 /\ watermark <= mirror.slot + MaxLag

Init ==
    /\ history = <<"active">>
    /\ watermark = 1
    /\ mirror = Empty
    /\ pending = FALSE
    /\ result = Missing

Advance(policy) ==
    /\ Tip < MaxSlot
    /\ history' = Append(history, policy)
    /\ UNCHANGED <<watermark, mirror, pending, result>>

Observe(slot) ==
    /\ watermark' = IF slot > watermark THEN slot ELSE watermark
    /\ UNCHANGED <<history, mirror, pending, result>>

Deliver(slot) ==
    /\ mirror' = IF slot > mirror.slot THEN Snapshot(slot, history[slot]) ELSE mirror
    /\ UNCHANGED <<history, watermark, pending, result>>

Request ==
    /\ ~pending
    /\ IF Fresh
       THEN /\ result' = Read("mirror", mirror, watermark)
            /\ UNCHANGED pending
       ELSE /\ result' = Missing
            /\ pending' = TRUE
    /\ UNCHANGED <<history, watermark, mirror>>

FinishRPC(slot) ==
    /\ pending
    /\ pending' = FALSE
    /\ IF slot >= watermark /\ slot >= mirror.slot
       THEN /\ result' = Read("rpc", Snapshot(slot, history[slot]), watermark)
            /\ mirror' = Snapshot(slot, history[slot])
       ELSE /\ result' = Read("unavailable", Empty, watermark)
            /\ UNCHANGED mirror
    /\ UNCHANGED <<history, watermark>>

LatestDelivery == Deliver(Tip)
LatestObservation == Observe(Tip)
CompleteFallback == \E slot \in 0..Tip : FinishRPC(slot)

Next ==
    \/ \E policy \in Policies : Advance(policy)
    \/ \E slot \in 1..Tip : Observe(slot)
    \/ \E slot \in 1..Tip : Deliver(slot)
    \/ Request
    \/ CompleteFallback

Spec == Init /\ [][Next]_vars
    /\ WF_vars(LatestDelivery) /\ WF_vars(LatestObservation) /\ WF_vars(CompleteFallback)

MirrorMatchesChain ==
    /\ mirror.slot \in 0..Tip
    /\ watermark \in 1..Tip
    /\ mirror.slot > 0 => mirror.policy = history[mirror.slot]

FreshResponses ==
    IF result.kind \in {"mirror", "rpc"}
    THEN /\ result.snapshot.slot \in 1..Tip
         /\ result.snapshot.policy = history[result.snapshot.slot]
         /\ result.watermark <= result.snapshot.slot +
               (IF result.kind = "rpc" THEN 0 ELSE MaxLag)
    ELSE result.snapshot = Empty

NeverRollBack == [] [mirror'.slot >= mirror.slot /\ watermark' >= watermark]_vars
EventuallyCaughtUp == <>[](mirror.slot = Tip /\ watermark = Tip)
EveryFallbackCompletes == pending ~> ~pending
====
