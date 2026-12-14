CREATE TABLE agent_control.execution_receipts (
    organization_id text NOT NULL,
    agent_id text NOT NULL,
    idempotency_key text NOT NULL CHECK (octet_length(idempotency_key) BETWEEN 1 AND 128),
    payload_hash bytea NOT NULL CHECK (octet_length(payload_hash) = 32),
    execution_id text NOT NULL,
    outcome text NOT NULL CHECK (outcome IN (
        'submitted', 'confirmed', 'denied', 'requires_approval', 'unresolved'
    )),
    signature text,
    signer_activity_id text,
    inspection_id text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, agent_id, idempotency_key),
    FOREIGN KEY (organization_id, agent_id) REFERENCES agent_control.agents (organization_id, id)
);
