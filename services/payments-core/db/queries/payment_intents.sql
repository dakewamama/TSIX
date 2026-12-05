-- name: CreateStoredPaymentIntent :one
INSERT INTO payments_intents.intents (
    intent_id, merchant_id, key_mode, amount, asset, network, destination, purpose, idempotency_key, expires_at
) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
RETURNING *;

-- name: GetStoredPaymentIntent :one
SELECT *
FROM payments_intents.intents
WHERE intent_id = $1 AND merchant_id = $2 AND key_mode = $3;

-- name: RecordPaymentConfirmation :one
-- The caller supplies the verified execution time, which can precede delivery.
UPDATE payments_intents.intents
SET status = 'processing', settlement_signature = sqlc.arg(signature), version = version + 1
WHERE intent_id = sqlc.arg(intent_id) AND merchant_id = sqlc.arg(merchant_id) AND key_mode = sqlc.arg(key_mode)
  AND status = 'requires_payment' AND version = sqlc.arg(expected_version)
  AND sqlc.arg(executed_at)::timestamptz < expires_at
RETURNING *;

-- name: RecordPaymentFinality :one
UPDATE payments_intents.intents
SET status = 'succeeded', version = version + 1
WHERE intent_id = sqlc.arg(intent_id) AND merchant_id = sqlc.arg(merchant_id) AND key_mode = sqlc.arg(key_mode)
  AND status = 'processing' AND version = sqlc.arg(expected_version) AND settlement_signature = sqlc.arg(signature)
RETURNING *;

-- name: ExpireStoredPaymentIntent :one
-- Callers must verify the intent is still unpaid through this finalized chain time.
UPDATE payments_intents.intents
SET status = 'expired', version = version + 1
WHERE intent_id = sqlc.arg(intent_id) AND merchant_id = sqlc.arg(merchant_id) AND key_mode = sqlc.arg(key_mode)
  AND status = 'requires_payment' AND version = sqlc.arg(expected_version) AND expires_at <= statement_timestamp()
  AND expires_at <= sqlc.arg(verified_unpaid_through)::timestamptz
RETURNING *;
