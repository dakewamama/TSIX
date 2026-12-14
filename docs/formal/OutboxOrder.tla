---- MODULE OutboxOrder ----
EXTENDS Integers, Sequences, FiniteSets

CONSTANTS Producers, Relays, Aggregates, MaxSeq, FailBudget, None

VARIABLES
    streamLock,  \* producer holding each aggregate's stream row lock
    pending,     \* sequence reserved by each producer's open transaction
    counter,     \* committed last_sequence per aggregate
    events,      \* committed outbox rows as <<aggregate, sequence>>
    commitOrder, \* ghost: sequences in the order their transactions committed
    jobs,        \* committed, unfinished relay jobs per aggregate
    cursorLock,  \* relay holding each aggregate's cursor row lock
    running,     \* aggregate whose job each relay is working
    cursor,      \* committed published_sequence per aggregate
    delivered,   \* every delivery the consumer saw, including redeliveries
    failures     \* injected publisher failures still allowed

vars == <<streamLock, pending, counter, events, commitOrder, jobs, cursorLock, running, cursor, delivered, failures>>

Init ==
    /\ streamLock = [a \in Aggregates |-> None]
    /\ pending = [p \in Producers |-> None]
    /\ counter = [a \in Aggregates |-> 0]
    /\ events = {}
    /\ commitOrder = [a \in Aggregates |-> <<>>]
    /\ jobs = [a \in Aggregates |-> 0]
    /\ cursorLock = [a \in Aggregates |-> None]
    /\ running = [r \in Relays |-> None]
    /\ cursor = [a \in Aggregates |-> 0]
    /\ delivered = [a \in Aggregates |-> <<>>]
    /\ failures = FailBudget

RelayVars == <<cursorLock, running, cursor, delivered, failures>>
ProducerVars == <<streamLock, pending, counter, events, commitOrder>>

\* NextOutboxSequence: the upsert waits for and then holds the stream row lock.
Reserve(p, a) ==
    /\ pending[p] = None
    /\ streamLock[a] = None
    /\ counter[a] < MaxSeq
    /\ streamLock' = [streamLock EXCEPT ![a] = p]
    /\ pending' = [pending EXCEPT ![p] = <<a, counter[a] + 1>>]
    /\ UNCHANGED <<counter, events, commitOrder, jobs>> /\ UNCHANGED RelayVars

\* The state change, outbox row, sequence and River job commit atomically.
Commit(p) ==
    /\ pending[p] # None
    /\ LET a == pending[p][1]
           s == pending[p][2]
       IN /\ counter' = [counter EXCEPT ![a] = s]
          /\ events' = events \cup {<<a, s>>}
          /\ commitOrder' = [commitOrder EXCEPT ![a] = Append(@, s)]
          /\ jobs' = [jobs EXCEPT ![a] = @ + 1]
          /\ streamLock' = [streamLock EXCEPT ![a] = None]
    /\ pending' = [pending EXCEPT ![p] = None]
    /\ UNCHANGED RelayVars

Rollback(p) ==
    /\ pending[p] # None
    /\ streamLock' = [streamLock EXCEPT ![pending[p][1]] = None]
    /\ pending' = [pending EXCEPT ![p] = None]
    /\ UNCHANGED <<counter, events, commitOrder, jobs>> /\ UNCHANGED RelayVars

Fetch(r, a) ==
    /\ running[r] = None
    /\ jobs[a] > 0
    /\ jobs' = [jobs EXCEPT ![a] = @ - 1]
    /\ running' = [running EXCEPT ![r] = a]
    /\ UNCHANGED <<cursorLock, cursor, delivered, failures>> /\ UNCHANGED ProducerVars

LockCursor(r) ==
    LET a == running[r] IN
    /\ a # None
    /\ cursorLock[a] = None
    /\ cursorLock' = [cursorLock EXCEPT ![a] = r]
    /\ UNCHANGED <<jobs, running, cursor, delivered, failures>> /\ UNCHANGED ProducerVars

Holding(r) == running[r] # None /\ cursorLock[running[r]] = r
NextVisible(a) == <<a, cursor[a] + 1>> \in events

\* Publish succeeds and the cursor advances in the same relay transaction.
Publish(r) ==
    LET a == running[r] IN
    /\ Holding(r) /\ NextVisible(a)
    /\ delivered' = [delivered EXCEPT ![a] = Append(@, cursor[a] + 1)]
    /\ cursor' = [cursor EXCEPT ![a] = @ + 1]
    /\ cursorLock' = [cursorLock EXCEPT ![a] = None]
    /\ UNCHANGED <<jobs, running, failures>> /\ UNCHANGED ProducerVars

\* The publisher fails before or after delivery; the relay transaction rolls
\* back and River schedules the job again.
Fail(r, lostAck) ==
    LET a == running[r] IN
    /\ Holding(r) /\ NextVisible(a)
    /\ failures > 0
    /\ failures' = failures - 1
    /\ delivered' = IF lostAck THEN [delivered EXCEPT ![a] = Append(@, cursor[a] + 1)] ELSE delivered
    /\ cursorLock' = [cursorLock EXCEPT ![a] = None]
    /\ running' = [running EXCEPT ![r] = None]
    /\ jobs' = [jobs EXCEPT ![a] = @ + 1]
    /\ UNCHANGED cursor /\ UNCHANGED ProducerVars

Drained(r) ==
    LET a == running[r] IN
    /\ Holding(r) /\ ~NextVisible(a)
    /\ cursorLock' = [cursorLock EXCEPT ![a] = None]
    /\ running' = [running EXCEPT ![r] = None]
    /\ UNCHANGED <<jobs, cursor, delivered, failures>> /\ UNCHANGED ProducerVars

RelayStep(r) ==
    \/ \E a \in Aggregates : Fetch(r, a)
    \/ LockCursor(r) \/ Publish(r) \/ Drained(r)
    \/ \E lostAck \in BOOLEAN : Fail(r, lostAck)

Next ==
    \/ \E p \in Producers, a \in Aggregates : Reserve(p, a)
    \/ \E p \in Producers : Commit(p) \/ Rollback(p)
    \/ \E r \in Relays : RelayStep(r)
    \/ UNCHANGED vars

Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A p \in Producers : WF_vars(Commit(p) \/ Rollback(p))
    /\ \A r \in Relays : WF_vars(\E a \in Aggregates : Fetch(r, a))
    /\ \A r \in Relays : WF_vars(LockCursor(r) \/ Publish(r) \/ Drained(r))

Range(s) == {s[i] : i \in DOMAIN s}
Prefix(s, n) == [i \in 1..n |-> s[i]]
RECURSIVE Dedup(_)
Dedup(s) ==
    IF Len(s) < 2 THEN s
    ELSE IF s[Len(s)] = s[Len(s) - 1] THEN Dedup(SubSeq(s, 1, Len(s) - 1))
    ELSE Append(Dedup(SubSeq(s, 1, Len(s) - 1)), s[Len(s)])

TypeOK ==
    /\ \A a \in Aggregates : cursor[a] <= counter[a] /\ counter[a] <= MaxSeq
    /\ failures \in 0..FailBudget

\* Sequence numbers follow commit order with no gaps.
CommitOrderIsSequence ==
    \A a \in Aggregates : commitOrder[a] = [i \in 1..counter[a] |-> i]

\* Every visible row has all its predecessors visible, so a relay never skips.
VisiblePrefix ==
    \A e \in events : \A s \in 1..e[2] : <<e[1], s>> \in events

\* The consumer sees each aggregate's commits in order, once each after
\* removing immediate redeliveries of an unacknowledged event.
DeliveredInCommitOrder ==
    \A a \in Aggregates :
        /\ Dedup(delivered[a]) = Prefix(commitOrder[a], Len(Dedup(delivered[a])))
        /\ Len(Dedup(delivered[a])) \in {cursor[a], cursor[a] + 1}

\* A duplicate is only a redelivery of the event right after the cursor.
OnlyImmediateRedelivery ==
    \A a \in Aggregates : \A i \in 2..Len(delivered[a]) :
        delivered[a][i] \in {delivered[a][i - 1], delivered[a][i - 1] + 1}

EveryCommitPublished ==
    \A a \in Aggregates, s \in 1..MaxSeq : (<<a, s>> \in events) ~> (cursor[a] >= s)
====
