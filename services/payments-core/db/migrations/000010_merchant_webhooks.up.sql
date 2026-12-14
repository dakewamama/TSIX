ALTER TABLE payments_outbox.events
    ADD COLUMN merchant_id text CHECK (char_length(merchant_id) BETWEEN 1 AND 64),
    ADD COLUMN key_mode text CHECK (key_mode IN ('test', 'live')),
    ADD CONSTRAINT events_tenant CHECK ((merchant_id IS NULL) = (key_mode IS NULL));

ALTER TABLE payments_merchants.api_keys
    DROP CONSTRAINT api_keys_scopes_check,
    ADD CONSTRAINT api_keys_scopes_check CHECK (
        cardinality(scopes) > 0
        AND scopes <@ ARRAY['intents:read', 'intents:write', 'webhooks:read', 'webhooks:write']::text[]
    );

CREATE TABLE payments_webhooks.endpoints (
    endpoint_id text PRIMARY KEY CHECK (endpoint_id ~ '^we_[0-9a-f]{32}$'),
    merchant_id text NOT NULL CHECK (char_length(merchant_id) BETWEEN 1 AND 64),
    key_mode text NOT NULL CHECK (key_mode IN ('test', 'live')),
    url text NOT NULL CHECK (char_length(url) <= 2048 AND url ~ '^https://[^/?#@]+'),
    description text CHECK (char_length(description) <= 500),
    secret_ciphertext bytea NOT NULL CHECK (octet_length(secret_ciphertext) = 60),
    idempotency_key text NOT NULL CHECK (char_length(idempotency_key) BETWEEN 1 AND 255),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    disabled_at timestamptz CHECK (disabled_at >= created_at),
    CONSTRAINT endpoints_idempotency_key UNIQUE (merchant_id, key_mode, idempotency_key)
);

CREATE INDEX endpoints_enabled ON payments_webhooks.endpoints (merchant_id, key_mode)
    WHERE disabled_at IS NULL;

CREATE TABLE payments_webhooks.deliveries (
    delivery_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    endpoint_id text NOT NULL REFERENCES payments_webhooks.endpoints (endpoint_id),
    message_id text NOT NULL CHECK (message_id ~ '^msg_[0-9]{1,19}$'),
    aggregate_type text NOT NULL CHECK (char_length(aggregate_type) BETWEEN 1 AND 64),
    aggregate_id text NOT NULL CHECK (char_length(aggregate_id) BETWEEN 1 AND 255),
    sequence bigint NOT NULL CHECK (sequence > 0),
    event_type text NOT NULL CHECK (char_length(event_type) BETWEEN 1 AND 128),
    body bytea NOT NULL,
    replay_of bigint REFERENCES payments_webhooks.deliveries (delivery_id),
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'succeeded', 'failed')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    last_attempt_at timestamptz,
    last_response_status integer CHECK (last_response_status BETWEEN 100 AND 599),
    last_error text CHECK (char_length(last_error) <= 200),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    completed_at timestamptz,
    CHECK ((status = 'pending') = (completed_at IS NULL))
);

CREATE UNIQUE INDEX deliveries_message ON payments_webhooks.deliveries (endpoint_id, message_id)
    WHERE replay_of IS NULL;
CREATE INDEX deliveries_chain ON payments_webhooks.deliveries (endpoint_id, aggregate_type, aggregate_id, sequence)
    WHERE status = 'pending' AND replay_of IS NULL;
CREATE INDEX deliveries_endpoint ON payments_webhooks.deliveries (endpoint_id, delivery_id DESC);
