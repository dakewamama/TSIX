-- name: CreateWebhookEndpoint :one
INSERT INTO payments_webhooks.endpoints (endpoint_id, merchant_id, key_mode, url, description, secret_ciphertext, idempotency_key)
VALUES ($1, $2, $3, $4, $5, $6, $7)
RETURNING endpoint_id, url, description, created_at, disabled_at;

-- name: ListWebhookEndpoints :many
SELECT endpoint_id, url, description, created_at, disabled_at
FROM payments_webhooks.endpoints
WHERE merchant_id = $1 AND key_mode = $2
ORDER BY created_at, endpoint_id;

-- name: GetWebhookEndpointSecret :one
SELECT secret_ciphertext
FROM payments_webhooks.endpoints
WHERE endpoint_id = $1 AND merchant_id = $2 AND key_mode = $3;

-- name: DisableWebhookEndpoint :one
UPDATE payments_webhooks.endpoints
SET disabled_at = COALESCE(disabled_at, statement_timestamp())
WHERE endpoint_id = $1 AND merchant_id = $2 AND key_mode = $3
RETURNING endpoint_id, url, description, created_at, disabled_at;

-- name: EnabledWebhookEndpoints :many
SELECT endpoint_id
FROM payments_webhooks.endpoints
WHERE merchant_id = $1 AND key_mode = $2 AND disabled_at IS NULL
ORDER BY endpoint_id;

-- name: InsertWebhookDelivery :one
INSERT INTO payments_webhooks.deliveries (endpoint_id, message_id, aggregate_type, aggregate_id, sequence, event_type, body)
VALUES ($1, $2, $3, $4, $5, $6, $7)
ON CONFLICT (endpoint_id, message_id) WHERE replay_of IS NULL DO NOTHING
RETURNING delivery_id;

-- name: LockWebhookChain :exec
SELECT pg_advisory_xact_lock(hashtextextended(sqlc.arg(endpoint_id)::text || '/' || sqlc.arg(aggregate_type)::text || '/' || sqlc.arg(aggregate_id)::text, 0));

-- name: NextWebhookChainDelivery :one
SELECT delivery_id
FROM payments_webhooks.deliveries
WHERE endpoint_id = $1 AND aggregate_type = $2 AND aggregate_id = $3
  AND status = 'pending' AND replay_of IS NULL
ORDER BY sequence
LIMIT 1;

-- name: GetWebhookDeliveryForSend :one
SELECT d.delivery_id, d.endpoint_id, d.message_id, d.aggregate_type, d.aggregate_id, d.replay_of,
       d.status, d.attempts, d.body, e.url, e.secret_ciphertext, e.disabled_at
FROM payments_webhooks.deliveries AS d
JOIN payments_webhooks.endpoints AS e USING (endpoint_id)
WHERE d.delivery_id = $1;

-- name: RecordWebhookAttempt :execrows
UPDATE payments_webhooks.deliveries
SET attempts = attempts + 1,
    last_attempt_at = statement_timestamp(),
    last_response_status = sqlc.narg(response_status),
    last_error = sqlc.narg(error),
    status = sqlc.arg(status)::text,
    completed_at = CASE WHEN sqlc.arg(status)::text = 'pending' THEN NULL ELSE statement_timestamp() END
WHERE delivery_id = sqlc.arg(delivery_id) AND status = 'pending';

-- name: FailWebhookDelivery :execrows
UPDATE payments_webhooks.deliveries
SET status = 'failed', completed_at = statement_timestamp(), last_error = $2
WHERE delivery_id = $1 AND status = 'pending';

-- name: ListWebhookDeliveries :many
SELECT d.delivery_id, d.message_id, d.event_type, d.aggregate_type, d.aggregate_id, d.sequence, d.replay_of,
       d.status, d.attempts, d.last_attempt_at, d.last_response_status, d.created_at, d.completed_at
FROM payments_webhooks.deliveries AS d
JOIN payments_webhooks.endpoints AS e USING (endpoint_id)
WHERE d.endpoint_id = $1 AND e.merchant_id = $2 AND e.key_mode = $3
ORDER BY d.delivery_id DESC
LIMIT 100;

-- name: WebhookEndpointExists :one
SELECT EXISTS (
    SELECT 1 FROM payments_webhooks.endpoints
    WHERE endpoint_id = $1 AND merchant_id = $2 AND key_mode = $3
);

-- name: GetWebhookDeliveryForReplay :one
SELECT d.status, e.disabled_at, d.endpoint_id, d.aggregate_type, d.aggregate_id,
       COALESCE(d.replay_of, d.delivery_id)::bigint AS original_id
FROM payments_webhooks.deliveries AS d
JOIN payments_webhooks.endpoints AS e USING (endpoint_id)
WHERE d.delivery_id = $1 AND e.merchant_id = $2 AND e.key_mode = $3
FOR UPDATE OF d;

-- name: PendingWebhookReplayExists :one
SELECT EXISTS (
    SELECT 1 FROM payments_webhooks.deliveries
    WHERE replay_of = sqlc.arg(original_id)::bigint AND status = 'pending'
);

-- name: ReplayWebhookDelivery :one
INSERT INTO payments_webhooks.deliveries (endpoint_id, message_id, aggregate_type, aggregate_id, sequence, event_type, body, replay_of)
SELECT source.endpoint_id, source.message_id, source.aggregate_type, source.aggregate_id, source.sequence,
       source.event_type, source.body, COALESCE(source.replay_of, source.delivery_id)
FROM payments_webhooks.deliveries AS source
WHERE source.delivery_id = sqlc.arg(delivery_id)
RETURNING deliveries.delivery_id, deliveries.message_id, deliveries.event_type, deliveries.aggregate_type,
          deliveries.aggregate_id, deliveries.sequence, deliveries.replay_of, deliveries.status, deliveries.attempts,
          deliveries.last_attempt_at, deliveries.last_response_status, deliveries.created_at, deliveries.completed_at;

-- name: StrandedWebhookDeliveries :many
-- Pending deliveries that should have a live River job and do not: replays, and
-- the head of each endpoint and aggregate chain. Discarded reports whether River
-- gave up on the delivery's job after its last attempt.
SELECT d.delivery_id,
       EXISTS (
           SELECT 1 FROM river_job AS j
           WHERE j.kind = 'payments_webhook_delivery' AND j.state = 'discarded'
             AND j.args->>'delivery_id' = d.delivery_id::text
       ) AS discarded
FROM payments_webhooks.deliveries AS d
WHERE d.status = 'pending'
  AND (
      d.replay_of IS NOT NULL
      OR d.sequence = (
          SELECT min(c.sequence) FROM payments_webhooks.deliveries AS c
          WHERE c.endpoint_id = d.endpoint_id AND c.aggregate_type = d.aggregate_type
            AND c.aggregate_id = d.aggregate_id AND c.status = 'pending' AND c.replay_of IS NULL
      )
  )
  AND NOT EXISTS (
      SELECT 1 FROM river_job AS j
      WHERE j.kind = 'payments_webhook_delivery'
        AND j.state IN ('available', 'pending', 'retryable', 'running', 'scheduled')
        AND j.args->>'delivery_id' = d.delivery_id::text
  )
ORDER BY d.delivery_id
LIMIT 100;

-- name: StrandedWebhookDelivery :one
-- StrandedWebhookDeliveries for one delivery, read again under its chain lock.
SELECT EXISTS (
           SELECT 1 FROM river_job AS j
           WHERE j.kind = 'payments_webhook_delivery' AND j.state = 'discarded'
             AND j.args->>'delivery_id' = d.delivery_id::text
       ) AS discarded
FROM payments_webhooks.deliveries AS d
WHERE d.status = 'pending'
  AND (
      d.replay_of IS NOT NULL
      OR d.sequence = (
          SELECT min(c.sequence) FROM payments_webhooks.deliveries AS c
          WHERE c.endpoint_id = d.endpoint_id AND c.aggregate_type = d.aggregate_type
            AND c.aggregate_id = d.aggregate_id AND c.status = 'pending' AND c.replay_of IS NULL
      )
  )
  AND NOT EXISTS (
      SELECT 1 FROM river_job AS j
      WHERE j.kind = 'payments_webhook_delivery'
        AND j.state IN ('available', 'pending', 'retryable', 'running', 'scheduled')
        AND j.args->>'delivery_id' = d.delivery_id::text
  )
  AND d.delivery_id = sqlc.arg(delivery_id);

-- name: WebhookDeliveryJobOwns :one
-- A delivery belongs to its oldest live job. A younger duplicate job does not send.
SELECT NOT EXISTS (
    SELECT 1 FROM river_job AS j
    WHERE j.kind = 'payments_webhook_delivery'
      AND j.state IN ('available', 'pending', 'retryable', 'running', 'scheduled')
      AND j.args->>'delivery_id' = sqlc.arg(delivery_id)::bigint::text
      AND j.id < sqlc.arg(job_id)::bigint
) AS owns;
