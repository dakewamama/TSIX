-- Rolling back removes ledger transactions and their accounting history.
DROP TRIGGER entries_append_only ON payments_ledger.entries;
DROP TRIGGER transactions_append_only ON payments_ledger.transactions;
DROP TRIGGER transactions_seal_only ON payments_ledger.transactions;
DROP TRIGGER transactions_check_balance ON payments_ledger.transactions;
DROP TRIGGER entries_require_open_batch ON payments_ledger.entries;
DROP TABLE payments_ledger.entries;
DROP TABLE payments_ledger.transactions;
DROP FUNCTION payments_ledger.reject_mutation();
DROP FUNCTION payments_ledger.check_seal();
DROP FUNCTION payments_ledger.check_balance();
DROP FUNCTION payments_ledger.reject_sealed_entry();
DROP SCHEMA payments_ledger;
