CREATE SCHEMA payments_merchants;

CREATE TABLE payments_merchants.merchants (
    merchant_id text PRIMARY KEY CHECK (merchant_id ~ '^[a-z0-9][a-z0-9_-]{0,63}$'),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE payments_merchants.api_keys (
    key_id text PRIMARY KEY CHECK (key_id ~ '^[a-f0-9]{32}$'),
    merchant_id text NOT NULL REFERENCES payments_merchants.merchants (merchant_id),
    key_digest bytea NOT NULL UNIQUE CHECK (octet_length(key_digest) = 32),
    key_mode text NOT NULL CHECK (key_mode IN ('test', 'live')),
    scopes text[] NOT NULL CHECK (
        cardinality(scopes) > 0 AND scopes <@ ARRAY['intents:read', 'intents:write']::text[]
    ),
    created_at timestamptz NOT NULL DEFAULT now(),
    revoked_at timestamptz
);
