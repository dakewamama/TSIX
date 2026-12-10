-- Rolling back removes stored payment intent terms and lifecycle records.
DROP TABLE payments_intents.intents;
DROP SCHEMA payments_intents;
