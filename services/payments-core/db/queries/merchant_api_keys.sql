-- name: CreateMerchant :exec
INSERT INTO payments_merchants.merchants (merchant_id) VALUES ($1)
ON CONFLICT (merchant_id) DO NOTHING;

-- name: IssueMerchantKey :execrows
INSERT INTO payments_merchants.api_keys (merchant_id, key_id, key_digest, key_mode, scopes)
SELECT m.merchant_id, sqlc.arg(key_id)::text, sqlc.arg(key_digest)::bytea,
       sqlc.arg(key_mode)::text, sqlc.arg(scopes)::text[]
FROM payments_merchants.merchants AS m
WHERE m.merchant_id = sqlc.arg(merchant_id);

-- name: FindActiveMerchantKey :one
SELECT merchant_id, key_id, scopes
FROM payments_merchants.api_keys
WHERE key_digest = $1 AND key_mode = $2 AND revoked_at IS NULL;

-- name: RevokeMerchantKey :execrows
UPDATE payments_merchants.api_keys
SET revoked_at = COALESCE(revoked_at, now())
WHERE merchant_id = $1 AND key_id = $2;
