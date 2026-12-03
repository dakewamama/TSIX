CREATE TABLE agent_control.chain_event_inbox (
    delivery_id text PRIMARY KEY,
    body bytea NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now()
);
