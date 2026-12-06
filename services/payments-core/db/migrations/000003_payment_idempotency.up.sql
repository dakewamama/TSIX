CREATE SCHEMA payments_idempotency;

CREATE TABLE payments_idempotency.requests (
    merchant_id text NOT NULL,
    key_mode text NOT NULL CHECK (key_mode IN ('test', 'live')),
    operation text NOT NULL,
    idempotency_key text NOT NULL CHECK (char_length(idempotency_key) BETWEEN 1 AND 255),
    request_hash bytea NOT NULL CHECK (octet_length(request_hash) = 32),
    lease_id text NOT NULL,
    locked_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    status_code smallint,
    response_body bytea,
    CHECK (
        (status_code IS NULL AND response_body IS NULL)
        OR (status_code IS NOT NULL AND status_code BETWEEN 200 AND 299 AND response_body IS NOT NULL)
    ),
    PRIMARY KEY (merchant_id, key_mode, operation, idempotency_key)
);
