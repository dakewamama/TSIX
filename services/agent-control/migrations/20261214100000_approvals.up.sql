CREATE TABLE agent_control.approvals (
    organization_id text NOT NULL,
    agent_id text NOT NULL,
    approval_id text NOT NULL CHECK (approval_id ~ '^[a-z0-9][a-z0-9_-]{0,63}$'),
    network text NOT NULL CHECK (network IN ('solana-devnet', 'solana-localnet', 'solana-mainnet')),
    mint text NOT NULL CHECK (octet_length(mint) BETWEEN 32 AND 44),
    amount text NOT NULL CHECK (amount ~ '^(0|[1-9][0-9]{0,19})$'),
    destination text NOT NULL CHECK (octet_length(destination) BETWEEN 32 AND 44),
    payer text NOT NULL CHECK (octet_length(payer) BETWEEN 32 AND 44),
    transaction_sha256 bytea NOT NULL CHECK (octet_length(transaction_sha256) = 32),
    terms_digest bytea NOT NULL CHECK (octet_length(terms_digest) = 32),
    owner_pubkey bytea NOT NULL CHECK (octet_length(owner_pubkey) = 32),
    status text NOT NULL CHECK (status IN ('pending', 'approved', 'rejected', 'expired', 'consumed')),
    owner_signature bytea CHECK (owner_signature IS NULL OR octet_length(owner_signature) = 64),
    magic_link_nonce text,
    magic_link_consumed boolean NOT NULL DEFAULT false,
    expires_at bigint NOT NULL CHECK (expires_at > 0),
    decided_at bigint,
    consumed_at bigint,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, agent_id, approval_id),
    FOREIGN KEY (organization_id, agent_id) REFERENCES agent_control.agents (organization_id, id)
);

CREATE INDEX approvals_agent_status_expiry
    ON agent_control.approvals (organization_id, agent_id, status, expires_at);
