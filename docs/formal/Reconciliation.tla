---- MODULE Reconciliation ----
EXTENDS Naturals

CONSTANT Intent
VARIABLES attempts, authority, observedEvidence, deliveries, ledgerPosts

vars == <<attempts, authority, observedEvidence, deliveries, ledgerPosts>>
Attempts == 1..2
DeliveryIDs == 1..2
Terminal == {"finalized", "authoritatively_failed"}
Unresolved == {"submitted", "ambiguous"}
Evidence(a, outcome) == <<Intent, a, outcome>>
EvidenceKeys == {Evidence(a, outcome) : a \in Attempts, outcome \in Terminal}

Init ==
    /\ attempts = [a \in Attempts |-> "unused"]
    /\ authority = [a \in Attempts |-> "unknown"]
    /\ observedEvidence = {}
    /\ deliveries = {}
    /\ ledgerPosts = 0

Submit(a) ==
    /\ attempts[a] = "unused"
    /\ (a = 2 => attempts[1] = "authoritatively_failed")
    /\ attempts' = [attempts EXCEPT ![a] = "submitted"]
    /\ UNCHANGED <<authority, observedEvidence, deliveries, ledgerPosts>>

Timeout(a) ==
    /\ attempts[a] = "submitted"
    /\ attempts' = [attempts EXCEPT ![a] = "ambiguous"]
    /\ UNCHANGED <<authority, observedEvidence, deliveries, ledgerPosts>>

\* An authoritative result is truthful, scoped to this attempt, and irreversible.
Resolve(a, outcome) ==
    /\ attempts[a] \in Unresolved
    /\ authority[a] = "unknown"
    /\ authority' = [authority EXCEPT ![a] = outcome]
    /\ UNCHANGED <<attempts, observedEvidence, deliveries, ledgerPosts>>

\* Each delivery carries the same evidence key even when its envelope ID changes.
\* Recording evidence, updating the attempt, and posting settlement are atomic.
Observe(a, id) ==
    LET outcome == authority[a]
        key == Evidence(a, outcome)
        isNew == key \notin observedEvidence
    IN /\ outcome \in Terminal
       /\ deliveries' = deliveries \cup {<<key, id>>}
       /\ observedEvidence' = observedEvidence \cup {key}
       /\ attempts' = IF isNew THEN [attempts EXCEPT ![a] = outcome] ELSE attempts
       /\ ledgerPosts' = IF isNew /\ outcome = "finalized"
                         THEN ledgerPosts + 1 ELSE ledgerPosts
       /\ UNCHANGED authority

ObserveAttempt(a) == \E id \in DeliveryIDs : Observe(a, id)

Next ==
    \/ \E a \in Attempts : Submit(a) \/ Timeout(a) \/ ObserveAttempt(a)
    \/ \E a \in Attempts, outcome \in Terminal : Resolve(a, outcome)
    \/ UNCHANGED vars

\* Once evidence exists, observation eventually runs. There is no deadline and
\* no fairness assumption that a provider will produce conclusive evidence.
Spec == Init /\ [][Next]_vars /\ \A a \in Attempts : WF_vars(ObserveAttempt(a))

TypeOK ==
    /\ attempts \in [Attempts -> {"unused"} \cup Unresolved \cup Terminal]
    /\ authority \in [Attempts -> {"unknown"} \cup Terminal]
    /\ observedEvidence \subseteq EvidenceKeys
    /\ deliveries \subseteq (EvidenceKeys \X DeliveryIDs)
    /\ ledgerPosts \in Nat

Status ==
    CASE attempts[2] # "unused" -> attempts[2]
      [] attempts[1] # "unused" -> attempts[1]
      [] OTHER -> "unused"

TimeoutIsVisible ==
    (\E a \in Attempts : attempts[a] = "ambiguous") => Status = "ambiguous"

FailoverNeedsVerifiedFailure ==
    attempts[2] # "unused" => Evidence(1, "authoritatively_failed") \in observedEvidence

TerminalNeedsEvidence ==
    \A a \in Attempts, outcome \in Terminal :
        (attempts[a] = outcome) <=>
            (authority[a] = outcome /\ Evidence(a, outcome) \in observedEvidence)

AtMostOneSettlementPost == ledgerPosts <= 1

SettlementMatchesFinalization ==
    (ledgerPosts = 1) <=> (\E a \in Attempts : attempts[a] = "finalized")

AmbiguityPersistsUntilObserved ==
    [] [\A a \in Attempts :
            (attempts[a] = "ambiguous" /\ observedEvidence' = observedEvidence)
            => attempts'[a] = "ambiguous"]_vars

KnownOutcomeEventuallyObserved ==
    \A a \in Attempts, outcome \in Terminal :
        (authority[a] = outcome) ~> (attempts[a] = outcome)
====
