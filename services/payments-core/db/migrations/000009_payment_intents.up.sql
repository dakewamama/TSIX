CREATE SCHEMA payments_intents;

CREATE TABLE payments_intents.intents (
    intent_id uuid PRIMARY KEY CHECK (substr(intent_id::text, 15, 1) = '7'),
    merchant_id text NOT NULL CHECK (char_length(merchant_id) BETWEEN 1 AND 64),
    key_mode text NOT NULL CHECK (key_mode IN ('test', 'live')),
    amount numeric NOT NULL CHECK (amount = trunc(amount) AND amount BETWEEN 1 AND 18446744073709551615),
    asset text NOT NULL CHECK (asset ~ '^[1-9A-HJ-NP-Za-km-z]{32,44}$'),
    network text NOT NULL CHECK (network IN ('solana-devnet', 'solana-localnet')),
    destination text NOT NULL CHECK (destination ~ '^[1-9A-HJ-NP-Za-km-z]{32,44}$'),
    purpose text CHECK (char_length(purpose) <= 500),
    idempotency_key text NOT NULL CHECK (char_length(idempotency_key) BETWEEN 1 AND 255),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    expires_at timestamptz NOT NULL CHECK (expires_at > created_at AND isfinite(expires_at)),
    status text NOT NULL DEFAULT 'requires_payment',
    version bigint NOT NULL DEFAULT 1 CHECK (version >= 1),
    settlement_signature text CHECK (settlement_signature ~ '^[1-9A-HJ-NP-Za-km-z]{64,88}$'),
    CHECK (
        (status IN ('requires_payment', 'expired', 'canceled', 'failed') AND settlement_signature IS NULL)
        OR (status IN ('processing', 'succeeded') AND settlement_signature IS NOT NULL)
    ),
    CONSTRAINT intents_idempotency_key UNIQUE (merchant_id, key_mode, idempotency_key)
);

CREATE UNIQUE INDEX intents_settlement_signature ON payments_intents.intents (settlement_signature)
    WHERE settlement_signature IS NOT NULL;
