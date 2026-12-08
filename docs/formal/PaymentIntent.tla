---- MODULE PaymentIntent ----
EXTENDS Naturals

CONSTANTS Intents, Gross, Fee, MaxTime
VARIABLES intents, clock

vars == <<intents, clock>>
Empty == [status |-> "absent", expiry |-> 0, payments |-> 0,
          debit |-> 0, merchantCredit |-> 0, treasuryCredit |-> 0]

Init ==
    /\ intents = [id \in Intents |-> Empty]
    /\ clock = 0

Open(id, expiry) ==
    /\ intents[id].status = "absent"
    /\ clock < expiry
    /\ intents' = [intents EXCEPT ![id].status = "open", ![id].expiry = expiry]
    /\ UNCHANGED clock

Pay(id) ==
    /\ intents[id].status = "open"
    /\ clock < intents[id].expiry
    /\ intents' = [intents EXCEPT ![id].status = "paid",
                  ![id].payments = @ + 1,
                  ![id].debit = @ + Gross,
                  ![id].merchantCredit = @ + (Gross - Fee),
                  ![id].treasuryCredit = @ + Fee]
    /\ UNCHANGED clock

Cancel(id) ==
    /\ intents[id].status = "open"
    /\ intents' = [intents EXCEPT ![id].status = "cancelled"]
    /\ UNCHANGED clock

Tick ==
    /\ clock < MaxTime
    /\ clock' = clock + 1
    /\ UNCHANGED intents

Next ==
    \/ \E id \in Intents, expiry \in 1..MaxTime : Open(id, expiry)
    \/ \E id \in Intents : Pay(id) \/ Cancel(id)
    \/ Tick
    \/ UNCHANGED vars

Spec == Init /\ [][Next]_vars

AtMostOneSettlement ==
    \A id \in Intents : intents[id].payments <= 1

BalancedSettlement ==
    \A id \in Intents :
        LET intent == intents[id]
        IN /\ intent.debit = intent.merchantCredit + intent.treasuryCredit
           /\ IF intent.status = "paid"
                 THEN /\ intent.debit = Gross
                      /\ intent.merchantCredit = Gross - Fee
                      /\ intent.treasuryCredit = Fee
                 ELSE /\ intent.debit = 0
                      /\ intent.merchantCredit = 0
                      /\ intent.treasuryCredit = 0

TerminalRecordsStayFixed ==
    [] [\A id \in Intents : intents[id].status \in {"paid", "cancelled"} =>
        intents'[id] = intents[id]]_vars

NoSettlementAtOrAfterExpiry ==
    [] [\A id \in Intents : intents[id].payments < intents'[id].payments =>
        clock < intents[id].expiry]_vars
====
