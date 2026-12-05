-- name: ReadPaymentIdempotency :one
SELECT request_hash, status_code, response_body,
       expires_at > now() AS retained,
       locked_at > now() - interval '30 seconds' AS lease_active
FROM payments_idempotency.requests
WHERE merchant_id = $1 AND key_mode = $2 AND operation = $3 AND idempotency_key = $4;

-- name: LockPaymentIdempotency :one
SELECT request_hash, status_code, response_body,
       expires_at > now() AS retained,
       locked_at > now() - interval '30 seconds' AS lease_active
FROM payments_idempotency.requests
WHERE merchant_id = $1 AND key_mode = $2 AND operation = $3 AND idempotency_key = $4
FOR UPDATE NOWAIT;

-- name: LockOwnedPaymentIdempotency :one
SELECT lease_id
FROM payments_idempotency.requests
WHERE merchant_id = $1 AND key_mode = $2 AND operation = $3 AND idempotency_key = $4
  AND lease_id = $5 AND status_code IS NULL
  AND locked_at > statement_timestamp() - interval '30 seconds'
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

-- name: PruneExpiredPaymentIdempotency :execrows
WITH expired AS (
    SELECT merchant_id, key_mode, operation, idempotency_key
    FROM payments_idempotency.requests
    WHERE expires_at <= statement_timestamp()
    ORDER BY expires_at
    LIMIT 1000
    FOR UPDATE SKIP LOCKED
)
DELETE FROM payments_idempotency.requests AS requests
USING expired
WHERE (requests.merchant_id, requests.key_mode, requests.operation, requests.idempotency_key)
    = (expired.merchant_id, expired.key_mode, expired.operation, expired.idempotency_key);
