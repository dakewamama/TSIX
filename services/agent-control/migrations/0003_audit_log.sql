CREATE TABLE agent_control.audit_events (
    organization_id text NOT NULL REFERENCES agent_control.organizations (id),
    sequence bigint NOT NULL CHECK (sequence > 0),
    agent_id text,
    occurred_at_ms bigint NOT NULL CHECK (occurred_at_ms > 0),
    kind text NOT NULL CHECK (kind IN (
        'organization_registered', 'agent_registered', 'request_authenticated',
        'policy_decision', 'approval_recorded', 'settlement_observed', 'allowance_changed'
    )),
    evidence text NOT NULL CHECK (octet_length(evidence) <= 16384 AND jsonb_typeof(evidence::jsonb) = 'object'),
    previous_hash bytea NOT NULL CHECK (octet_length(previous_hash) = 32),
    entry_hash bytea NOT NULL CHECK (octet_length(entry_hash) = 32),
    PRIMARY KEY (organization_id, sequence),
    FOREIGN KEY (organization_id, agent_id) REFERENCES agent_control.agents (organization_id, id)
);

CREATE TABLE agent_control.audit_heads (
    organization_id text PRIMARY KEY REFERENCES agent_control.organizations (id),
    sequence bigint NOT NULL,
    entry_hash bytea NOT NULL CHECK (octet_length(entry_hash) = 32),
    FOREIGN KEY (organization_id, sequence) REFERENCES agent_control.audit_events (organization_id, sequence)
);

CREATE FUNCTION agent_control.reject_audit_mutation() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'audit events are append-only' USING ERRCODE = '55000';
END;
$$;

CREATE TRIGGER audit_events_no_row_mutation
BEFORE UPDATE OR DELETE ON agent_control.audit_events
FOR EACH ROW EXECUTE FUNCTION agent_control.reject_audit_mutation();

CREATE TRIGGER audit_events_no_truncate
BEFORE TRUNCATE ON agent_control.audit_events
FOR EACH STATEMENT EXECUTE FUNCTION agent_control.reject_audit_mutation();
