-- name: NextOutboxSequence :one
INSERT INTO payments_outbox.streams AS streams (aggregate_type, aggregate_id, last_sequence)
VALUES ($1, $2, 1)
ON CONFLICT (aggregate_type, aggregate_id) DO UPDATE SET last_sequence = streams.last_sequence + 1
RETURNING last_sequence;

-- name: InsertOutboxEvent :one
INSERT INTO payments_outbox.events (aggregate_type, aggregate_id, sequence, event_type, payload, merchant_id, key_mode)
VALUES ($1, $2, $3, $4, $5, $6, $7)
RETURNING id;

-- name: LockOutboxCursor :one
INSERT INTO payments_outbox.cursors AS cursors (aggregate_type, aggregate_id)
VALUES ($1, $2)
ON CONFLICT (aggregate_type, aggregate_id) DO UPDATE SET published_sequence = cursors.published_sequence
RETURNING published_sequence;

-- name: NextUnpublishedOutboxEvent :one
SELECT id, sequence, event_type, payload, created_at, merchant_id, key_mode
FROM payments_outbox.events
WHERE aggregate_type = $1 AND aggregate_id = $2 AND sequence > $3
ORDER BY sequence
LIMIT 1;

-- name: AdvanceOutboxCursor :execrows
UPDATE payments_outbox.cursors
SET published_sequence = $3
WHERE aggregate_type = $1 AND aggregate_id = $2 AND published_sequence = $3 - 1;

-- name: StrandedOutboxAggregates :many
-- Aggregates with committed, unpublished events and no live relay job, which
-- happens after River discards a relay job at its maximum attempts.
SELECT s.aggregate_type, s.aggregate_id
FROM payments_outbox.streams AS s
LEFT JOIN payments_outbox.cursors AS c USING (aggregate_type, aggregate_id)
WHERE COALESCE(c.published_sequence, 0) < s.last_sequence
  AND NOT EXISTS (
      SELECT 1 FROM river_job AS j
      WHERE j.kind = 'payments_outbox_relay'
        AND j.state IN ('available', 'pending', 'retryable', 'running', 'scheduled')
        AND j.args->>'aggregate_type' = s.aggregate_type
        AND j.args->>'aggregate_id' = s.aggregate_id
  )
ORDER BY s.aggregate_type, s.aggregate_id
LIMIT 100;

-- name: CountDiscardedOutboxRelays :one
SELECT count(*) FROM river_job WHERE kind = 'payments_outbox_relay' AND state = 'discarded';
