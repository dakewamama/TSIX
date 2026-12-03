CREATE TABLE agent_control.organizations (
    id text PRIMARY KEY CHECK (id ~ '^[a-z0-9][a-z0-9_-]{0,63}$')
);

CREATE TABLE agent_control.agents (
    organization_id text NOT NULL REFERENCES agent_control.organizations (id),
    id text NOT NULL CHECK (id ~ '^[a-z0-9][a-z0-9_-]{0,63}$'),
    wallet bytea NOT NULL CHECK (octet_length(wallet) = 32),
    request_key bytea NOT NULL CHECK (octet_length(request_key) = 32),
    PRIMARY KEY (organization_id, id)
);

CREATE TABLE agent_control.request_nonces (
    organization_id text NOT NULL,
    agent_id text NOT NULL,
    nonce text NOT NULL CHECK (nonce ~ '^[A-Za-z0-9_-]{16,64}$'),
    expires_at bigint NOT NULL,
    PRIMARY KEY (organization_id, agent_id, nonce),
    FOREIGN KEY (organization_id, agent_id) REFERENCES agent_control.agents (organization_id, id)
);

CREATE INDEX request_nonces_agent_expiry
    ON agent_control.request_nonces (organization_id, agent_id, expires_at);
