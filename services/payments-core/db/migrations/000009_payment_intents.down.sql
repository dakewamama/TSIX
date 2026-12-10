-- Rolling back removes stored payment intent terms and lifecycle records.
DROP INDEX payments_intents.intents_settlement_signature;
DROP TABLE payments_intents.intents;
DROP SCHEMA payments_intents;
