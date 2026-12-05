-- name: ReadPaymentIdempotency :one
SELECT request_hash, lease_id, status_code, response_body,
       expires_at > now() AS retained,
       locked_at > now() - interval '30 seconds' AS lease_active
FROM payments_idempotency.requests
WHERE merchant_id = $1 AND key_mode = $2 AND operation = $3 AND idempotency_key = $4;

-- name: LockPaymentIdempotency :one
SELECT request_hash, lease_id, status_code, response_body,
       expires_at > now() AS retained,
       locked_at > now() - interval '30 seconds' AS lease_active
FROM payments_idempotency.requests
WHERE merchant_id = $1 AND key_mode = $2 AND operation = $3 AND idempotency_key = $4
FOR UPDATE NOWAIT;

-- name: InsertPaymentIdempotency :execrows
INSERT INTO payments_idempotency.requests (
    merchant_id, key_mode, operation, idempotency_key, request_hash, lease_id, locked_at, expires_at
) VALUES ($1, $2, $3, $4, $5, $6, now(), now() + interval '24 hours')
ON CONFLICT DO NOTHING;

-- name: ReplacePaymentIdempotency :exec
UPDATE payments_idempotency.requests
SET request_hash = $5, lease_id = $6, locked_at = now(),
    expires_at = CASE WHEN expires_at <= now() THEN now() + interval '24 hours' ELSE expires_at END,
    status_code = NULL, response_body = NULL
WHERE merchant_id = $1 AND key_mode = $2 AND operation = $3 AND idempotency_key = $4;

-- name: CompletePaymentIdempotency :exec
UPDATE payments_idempotency.requests
SET status_code = $5, response_body = coalesce(sqlc.narg(response_body)::bytea, ''::bytea),
    expires_at = statement_timestamp() + interval '24 hours'
WHERE merchant_id = $1 AND key_mode = $2 AND operation = $3 AND idempotency_key = $4;

-- name: ReleasePaymentIdempotency :exec
DELETE FROM payments_idempotency.requests
WHERE merchant_id = $1 AND key_mode = $2 AND operation = $3 AND idempotency_key = $4
  AND lease_id = $5 AND status_code IS NULL;
