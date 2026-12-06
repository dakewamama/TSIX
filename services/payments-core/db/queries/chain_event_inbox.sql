-- name: InsertChainDelivery :execrows
INSERT INTO payments_webhooks.chain_event_inbox (delivery_id, body)
VALUES (sqlc.arg(delivery_id), sqlc.arg(body))
ON CONFLICT (delivery_id) DO NOTHING;

-- name: ChainDeliveryMatches :one
SELECT body = sqlc.arg(body)::bytea AS matches
FROM payments_webhooks.chain_event_inbox
WHERE delivery_id = sqlc.arg(delivery_id);
