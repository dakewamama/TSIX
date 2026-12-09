-- Rolling back removes outbox events, including events that were never published.
DROP TRIGGER events_append_only ON payments_outbox.events;
DROP TABLE payments_outbox.cursors;
DROP TABLE payments_outbox.events;
DROP TABLE payments_outbox.streams;
DROP FUNCTION payments_outbox.reject_mutation();
DROP SCHEMA payments_outbox;
