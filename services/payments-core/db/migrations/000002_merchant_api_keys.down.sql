-- This rollback removes merchant registrations and revokes the credentials stored here.
DROP TABLE payments_merchants.api_keys;
DROP TABLE payments_merchants.merchants;
DROP SCHEMA payments_merchants;
