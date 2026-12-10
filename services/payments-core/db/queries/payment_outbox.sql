-- name: NextOutboxSequence :one
INSERT INTO payments_outbox.streams AS streams (aggregate_type, aggregate_id, last_sequence)
VALUES ($1, $2, 1)
ON CONFLICT (aggregate_type, aggregate_id) DO UPDATE SET last_sequence = streams.last_sequence + 1
RETURNING last_sequence;

-- name: InsertOutboxEvent :one
INSERT INTO payments_outbox.events (aggregate_type, aggregate_id, sequence, event_type, payload)
VALUES ($1, $2, $3, $4, $5)
RETURNING id;

-- name: LockOutboxCursor :one
INSERT INTO payments_outbox.cursors AS cursors (aggregate_type, aggregate_id)
VALUES ($1, $2)
ON CONFLICT (aggregate_type, aggregate_id) DO UPDATE SET published_sequence = cursors.published_sequence
RETURNING published_sequence;

-- name: NextUnpublishedOutboxEvent :one
SELECT id, sequence, event_type, payload, created_at
FROM payments_outbox.events
WHERE aggregate_type = $1 AND aggregate_id = $2 AND sequence > $3
ORDER BY sequence
LIMIT 1;

-- name: AdvanceOutboxCursor :execrows
UPDATE payments_outbox.cursors
SET published_sequence = $3
WHERE aggregate_type = $1 AND aggregate_id = $2 AND published_sequence = $3 - 1;
