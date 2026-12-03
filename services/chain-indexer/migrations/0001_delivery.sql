CREATE SCHEMA chain_indexer;

CREATE TABLE chain_indexer.observations (
    network text NOT NULL,
    signature text NOT NULL,
    slot bigint NOT NULL CHECK (slot >= 0),
    next_check timestamptz NOT NULL DEFAULT now(),
    complete boolean NOT NULL DEFAULT false,
    PRIMARY KEY (network, signature, slot)
);

CREATE INDEX observations_due ON chain_indexer.observations (network, next_check)
    WHERE NOT complete;

CREATE TABLE chain_indexer.events (
    network text NOT NULL,
    signature text NOT NULL,
    slot bigint NOT NULL,
    event_id text NOT NULL,
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    PRIMARY KEY (network, signature, slot, event_id),
    FOREIGN KEY (network, signature, slot) REFERENCES chain_indexer.observations (network, signature, slot)
);

CREATE TABLE chain_indexer.deliveries (
    consumer text NOT NULL,
    network text NOT NULL,
    event_id text NOT NULL,
    commitment text NOT NULL CHECK (commitment IN ('confirmed', 'finalized')),
    body text NOT NULL CHECK (jsonb_typeof(body::jsonb) = 'object'),
    attempts bigint NOT NULL DEFAULT 0,
    next_attempt timestamptz NOT NULL DEFAULT now(),
    delivered_at timestamptz,
    PRIMARY KEY (consumer, network, event_id, commitment)
);

CREATE INDEX deliveries_due ON chain_indexer.deliveries (network, next_attempt)
    WHERE delivered_at IS NULL;
