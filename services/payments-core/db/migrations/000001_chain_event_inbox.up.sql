CREATE SCHEMA IF NOT EXISTS payments_webhooks;

CREATE TABLE IF NOT EXISTS payments_webhooks.chain_event_inbox (
    delivery_id text PRIMARY KEY,
    body bytea NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now()
);
