---- MODULE PaymentRetry ----
EXTENDS Naturals

CONSTANTS Scopes, Bodies, MaxLeases
VARIABLES records, jobs, jobLease, reply

vars == <<records, jobs, jobLease, reply>>
Empty == [phase |-> "empty", body |-> CHOOSE b \in Bodies : TRUE, lease |-> 0]
NoReply == [scope |-> CHOOSE s \in Scopes : TRUE,
            body |-> Empty.body, result |-> "none"]

Init ==
    /\ records = [s \in Scopes |-> Empty]
    /\ jobs = [s \in Scopes |-> 0]
    /\ jobLease = [s \in Scopes |-> 0]
    /\ reply = NoReply

Request(s, b) ==
    LET entry == records[s]
        result == IF entry.phase = "empty" THEN "accepted"
                  ELSE IF entry.body # b THEN "mismatch"
                  ELSE IF entry.phase = "expired" THEN "accepted"
                  ELSE IF entry.phase = "pending" THEN "in_progress"
                  ELSE "replay"
    IN /\ (result = "accepted" => entry.lease < MaxLeases)
       /\ reply' = [scope |-> s, body |-> b, result |-> result]
       /\ records' = IF result = "accepted"
                     THEN [records EXCEPT ![s] =
                            [phase |-> "pending", body |-> b, lease |-> entry.lease + 1]]
                     ELSE records
       /\ UNCHANGED <<jobs, jobLease>>

Commit(s, lease) ==
    /\ records[s].phase = "pending"
    /\ records[s].lease = lease
    /\ records' = [records EXCEPT ![s].phase = "complete"]
    /\ jobs' = [jobs EXCEPT ![s] = @ + 1]
    /\ jobLease' = [jobLease EXCEPT ![s] = lease]
    /\ reply' = NoReply

Abort(s, lease) ==
    /\ records[s].phase = "pending"
    /\ records[s].lease = lease
    /\ records' = [records EXCEPT ![s].phase = "empty"]
    /\ UNCHANGED <<jobs, jobLease>>
    /\ reply' = NoReply

ExpireLease(s) ==
    /\ records[s].phase = "pending"
    /\ records' = [records EXCEPT ![s].phase = "expired"]
    /\ UNCHANGED <<jobs, jobLease>>
    /\ reply' = NoReply

Next ==
    \/ \E s \in Scopes, b \in Bodies : Request(s, b)
    \/ \E s \in Scopes : \E lease \in 1..records[s].lease : Commit(s, lease) \/ Abort(s, lease)
    \/ \E s \in Scopes : ExpireLease(s)
    \/ UNCHANGED vars

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ records \in [Scopes -> [phase : {"empty", "pending", "expired", "complete"},
                               body : Bodies, lease : 0..MaxLeases]]
    /\ jobs \in [Scopes -> Nat]
    /\ jobLease \in [Scopes -> 0..MaxLeases]
    /\ reply \in [scope : Scopes, body : Bodies,
                  result : {"none", "accepted", "mismatch", "in_progress", "replay"}]

OneJobPerScope == \A s \in Scopes : jobs[s] <= 1

CompletionHasJob ==
    \A s \in Scopes : (records[s].phase = "complete") <=> (jobs[s] = 1)

OnlyCurrentLeaseCommits ==
    \A s \in Scopes : jobs[s] = 1 => jobLease[s] = records[s].lease

ReplyMatchesRecord ==
    LET entry == records[reply.scope]
    IN CASE reply.result = "none" -> TRUE
         [] reply.result = "mismatch" -> entry.phase # "empty" /\ entry.body # reply.body
         [] reply.result = "replay" -> entry.phase = "complete" /\ entry.body = reply.body
         [] OTHER -> entry.phase = "pending" /\ entry.body = reply.body

CompletedRecordsStayFixed ==
    [] [\A s \in Scopes : records[s].phase = "complete" => records'[s] = records[s]]_vars
====
