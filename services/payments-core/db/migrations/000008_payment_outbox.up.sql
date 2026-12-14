CREATE SCHEMA payments_outbox;

CREATE TABLE payments_outbox.streams (
    aggregate_type text NOT NULL CHECK (char_length(aggregate_type) BETWEEN 1 AND 64),
    aggregate_id text NOT NULL CHECK (char_length(aggregate_id) BETWEEN 1 AND 255),
    last_sequence bigint NOT NULL CHECK (last_sequence > 0),
    PRIMARY KEY (aggregate_type, aggregate_id)
);

CREATE TABLE payments_outbox.events (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    aggregate_type text NOT NULL,
    aggregate_id text NOT NULL,
    sequence bigint NOT NULL CHECK (sequence > 0),
    event_type text NOT NULL CHECK (char_length(event_type) BETWEEN 1 AND 128),
    payload jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    UNIQUE (aggregate_type, aggregate_id, sequence),
    FOREIGN KEY (aggregate_type, aggregate_id) REFERENCES payments_outbox.streams (aggregate_type, aggregate_id)
);

CREATE TABLE payments_outbox.cursors (
    aggregate_type text NOT NULL,
    aggregate_id text NOT NULL,
    published_sequence bigint NOT NULL DEFAULT 0 CHECK (published_sequence >= 0),
    PRIMARY KEY (aggregate_type, aggregate_id),
    FOREIGN KEY (aggregate_type, aggregate_id) REFERENCES payments_outbox.streams (aggregate_type, aggregate_id)
);

CREATE FUNCTION payments_outbox.reject_mutation() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'outbox events are append-only' USING ERRCODE = '55000';
END;
$$;

CREATE TRIGGER events_append_only
BEFORE UPDATE OR DELETE OR TRUNCATE ON payments_outbox.events
FOR EACH STATEMENT EXECUTE FUNCTION payments_outbox.reject_mutation();

REVOKE UPDATE, DELETE, TRUNCATE ON payments_outbox.events FROM PUBLIC, CURRENT_USER;
