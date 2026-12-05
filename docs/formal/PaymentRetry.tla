---- MODULE PaymentRetry ----
EXTENDS Naturals

CONSTANTS Scopes, Bodies
VARIABLES records, jobs, reply

vars == <<records, jobs, reply>>
Empty == [phase |-> "empty", body |-> CHOOSE b \in Bodies : TRUE]
NoReply == [scope |-> CHOOSE s \in Scopes : TRUE,
            body |-> Empty.body, result |-> "none"]

Init ==
    /\ records = [s \in Scopes |-> Empty]
    /\ jobs = [s \in Scopes |-> 0]
    /\ reply = NoReply

Request(s, b) ==
    LET entry == records[s]
        result == IF entry.phase = "empty" THEN "accepted"
                  ELSE IF entry.body # b THEN "mismatch"
                  ELSE IF entry.phase = "pending" THEN "in_progress"
                  ELSE "replay"
    IN /\ reply' = [scope |-> s, body |-> b, result |-> result]
       /\ records' = IF result = "accepted"
                     THEN [records EXCEPT ![s] = [phase |-> "pending", body |-> b]]
                     ELSE records
       /\ UNCHANGED jobs

Commit(s) ==
    /\ records[s].phase = "pending"
    /\ records' = [records EXCEPT ![s].phase = "complete"]
    /\ jobs' = [jobs EXCEPT ![s] = @ + 1]
    /\ reply' = NoReply

Abort(s) ==
    /\ records[s].phase = "pending"
    /\ records' = [records EXCEPT ![s] = Empty]
    /\ UNCHANGED jobs
    /\ reply' = NoReply

Next ==
    \/ \E s \in Scopes, b \in Bodies : Request(s, b)
    \/ \E s \in Scopes : Commit(s) \/ Abort(s)

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ records \in [Scopes -> [phase : {"empty", "pending", "complete"}, body : Bodies]]
    /\ jobs \in [Scopes -> Nat]
    /\ reply \in [scope : Scopes, body : Bodies,
                  result : {"none", "accepted", "mismatch", "in_progress", "replay"}]

OneJobPerScope == \A s \in Scopes : jobs[s] <= 1

CompletionHasJob ==
    \A s \in Scopes : (records[s].phase = "complete") <=> (jobs[s] = 1)

ReplyMatchesRecord ==
    LET entry == records[reply.scope]
    IN CASE reply.result = "none" -> TRUE
         [] reply.result = "mismatch" -> entry.phase # "empty" /\ entry.body # reply.body
         [] reply.result = "replay" -> entry.phase = "complete" /\ entry.body = reply.body
         [] OTHER -> entry.phase = "pending" /\ entry.body = reply.body

CompletedRecordsStayFixed ==
    [] [\A s \in Scopes : records[s].phase = "complete" => records'[s] = records[s]]_vars
====
