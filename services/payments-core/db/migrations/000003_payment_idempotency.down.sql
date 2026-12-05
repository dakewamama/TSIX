-- Rolling back removes stored payment responses and reservations.
DROP TABLE payments_idempotency.requests;
DROP SCHEMA payments_idempotency;
