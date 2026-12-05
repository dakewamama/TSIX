CREATE SCHEMA payments_ledger;

CREATE TABLE payments_ledger.transactions (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    merchant_id text NOT NULL CHECK (char_length(merchant_id) BETWEEN 1 AND 64),
    key_mode text NOT NULL CHECK (key_mode IN ('test', 'live')),
    reference text NOT NULL CHECK (char_length(reference) BETWEEN 1 AND 255),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    sealed boolean NOT NULL DEFAULT false,
    UNIQUE (merchant_id, key_mode, reference)
);

CREATE TABLE payments_ledger.entries (
    transaction_id bigint NOT NULL REFERENCES payments_ledger.transactions (id),
    position integer NOT NULL CHECK (position >= 0),
    account text NOT NULL CHECK (char_length(account) BETWEEN 1 AND 200),
    mint text NOT NULL CHECK (mint ~ '^[1-9A-HJ-NP-Za-km-z]{32,44}$'),
    amount numeric NOT NULL CHECK (amount = trunc(amount) AND amount <> 0 AND abs(amount) <= 18446744073709551615),
    PRIMARY KEY (transaction_id, position)
);

CREATE FUNCTION payments_ledger.reject_sealed_entry() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM payments_ledger.transactions
        WHERE id = NEW.transaction_id AND NOT sealed
    ) THEN
        RAISE EXCEPTION 'ledger entries require an open batch'
            USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER entries_require_open_batch
BEFORE INSERT ON payments_ledger.entries
FOR EACH ROW EXECUTE FUNCTION payments_ledger.reject_sealed_entry();

CREATE FUNCTION payments_ledger.check_balance() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM payments_ledger.transactions WHERE id = NEW.id AND sealed)
       OR NOT EXISTS (SELECT 1 FROM payments_ledger.entries WHERE transaction_id = NEW.id)
       OR EXISTS (
           SELECT mint FROM payments_ledger.entries WHERE transaction_id = NEW.id
           GROUP BY mint HAVING SUM(amount) <> 0
       ) THEN
        RAISE EXCEPTION 'ledger transaction must be sealed and balance independently for each mint'
            USING ERRCODE = '23514';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER transactions_check_balance
AFTER INSERT ON payments_ledger.transactions
DEFERRABLE INITIALLY DEFERRED
FOR EACH ROW EXECUTE FUNCTION payments_ledger.check_balance();

CREATE FUNCTION payments_ledger.check_seal() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NOT OLD.sealed AND NEW.sealed
       AND (to_jsonb(OLD) - 'sealed') = (to_jsonb(NEW) - 'sealed') THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'ledger history is append-only' USING ERRCODE = '55000';
END;
$$;

CREATE TRIGGER transactions_seal_only
BEFORE UPDATE ON payments_ledger.transactions
FOR EACH ROW EXECUTE FUNCTION payments_ledger.check_seal();

CREATE FUNCTION payments_ledger.reject_mutation() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'ledger history is append-only' USING ERRCODE = '55000';
END;
$$;

CREATE TRIGGER transactions_append_only
BEFORE DELETE OR TRUNCATE ON payments_ledger.transactions
FOR EACH STATEMENT EXECUTE FUNCTION payments_ledger.reject_mutation();

CREATE TRIGGER entries_append_only
BEFORE UPDATE OR DELETE OR TRUNCATE ON payments_ledger.entries
FOR EACH STATEMENT EXECUTE FUNCTION payments_ledger.reject_mutation();

REVOKE UPDATE, DELETE, TRUNCATE ON payments_ledger.transactions, payments_ledger.entries FROM PUBLIC, CURRENT_USER;
GRANT UPDATE (sealed) ON payments_ledger.transactions TO CURRENT_USER;
