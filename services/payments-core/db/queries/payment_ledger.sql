-- name: InsertLedgerTransaction :one
INSERT INTO payments_ledger.transactions (merchant_id, key_mode, reference)
VALUES ($1, $2, $3)
ON CONFLICT (merchant_id, key_mode, reference) DO NOTHING
RETURNING id;

-- name: GetLedgerTransaction :one
SELECT id
FROM payments_ledger.transactions
WHERE merchant_id = $1 AND key_mode = $2 AND reference = $3;

-- name: ListLedgerEntries :many
SELECT account, mint, trunc(amount)::text AS amount
FROM payments_ledger.entries
WHERE transaction_id = $1
ORDER BY position;

-- name: InsertLedgerEntry :exec
INSERT INTO payments_ledger.entries (transaction_id, position, account, mint, amount)
VALUES ($1, $2, $3, $4, $5);

-- name: SealLedgerTransaction :exec
UPDATE payments_ledger.transactions SET sealed = true WHERE id = $1;
