---- MODULE LedgerBatch ----
EXTENDS Integers, Sequences

CONSTANTS BatchIDs, MintA, MintB
VARIABLES staged, committed

vars == <<staged, committed>>
Mints == {MintA, MintB}
Debit(m, units) == [mint |-> m, amount |-> -units]
Credit(m, units) == [mint |-> m, amount |-> units]
Candidates == {
    <<Debit(MintA, 2), Credit(MintA, 2)>>,
    <<Debit(MintA, 2), Credit(MintA, 2), Debit(MintB, 1), Credit(MintB, 1)>>,
    <<Debit(MintA, 2), Credit(MintB, 2)>>,
    <<Debit(MintA, 2), Credit(MintA, 1)>>
}

RECURSIVE Net(_, _)
Net(entries, mint) ==
    IF Len(entries) = 0 THEN 0
    ELSE (IF Head(entries).mint = mint THEN Head(entries).amount ELSE 0)
         + Net(Tail(entries), mint)

Init ==
    /\ staged = [id \in BatchIDs |-> <<>>]
    /\ committed = [id \in BatchIDs |-> <<>>]

Stage(id, entries) ==
    /\ staged[id] = <<>>
    /\ committed[id] = <<>>
    /\ staged' = [staged EXCEPT ![id] = entries]
    /\ UNCHANGED committed

Commit(id) ==
    /\ staged[id] # <<>>
    /\ committed[id] = <<>>
    /\ \A mint \in Mints : Net(staged[id], mint) = 0
    /\ committed' = [committed EXCEPT ![id] = staged[id]]
    /\ staged' = [staged EXCEPT ![id] = <<>>]

Rollback(id) ==
    /\ staged[id] # <<>>
    /\ staged' = [staged EXCEPT ![id] = <<>>]
    /\ UNCHANGED committed

Next ==
    \/ \E id \in BatchIDs, entries \in Candidates : Stage(id, entries)
    \/ \E id \in BatchIDs : Commit(id) \/ Rollback(id)
    \/ UNCHANGED vars

Spec == Init /\ [][Next]_vars

BalancedByMint ==
    \A id \in BatchIDs, mint \in Mints : Net(committed[id], mint) = 0

HistoryStaysFixed ==
    [] [\A id \in BatchIDs : committed[id] # <<>> => committed'[id] = committed[id]]_vars
====
