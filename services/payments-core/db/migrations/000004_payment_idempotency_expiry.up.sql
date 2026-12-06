CREATE INDEX payment_idempotency_expiry ON payments_idempotency.requests (expires_at);
