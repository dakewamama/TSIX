use sqlx_core::{query::query, query_as::query_as};
use sqlx_postgres::PgPool;

use crate::helius::{ChainEvent, Network};

type Error = Box<dyn std::error::Error + Send + Sync>;
pub const CONSUMERS: [&str; 2] = ["payments-core", "agent-control"];

#[derive(Clone)]
pub struct Queue {
    db: PgPool,
    network: &'static str,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct BackfillCursor {
    pub checkpoint: Option<String>,
    pub head: Option<String>,
    pub before: Option<String>,
    pub revision: i64,
}

impl Queue {
    pub fn new(db: PgPool, network: Network) -> Self {
        Self {
            db,
            network: network.label(),
        }
    }

    pub async fn backfill_cursor(&self, program: &str) -> Result<BackfillCursor, sqlx_core::Error> {
        let row = query_as(
            "SELECT checkpoint, scan_head, scan_before, revision
             FROM chain_indexer.backfill_cursors WHERE network = $1 AND program = $2",
        )
        .bind(self.network)
        .bind(program)
        .fetch_optional(&self.db)
        .await?;
        Ok(row.map_or_else(
            BackfillCursor::default,
            |(checkpoint, head, before, revision)| BackfillCursor {
                checkpoint,
                head,
                before,
                revision,
            },
        ))
    }

    pub async fn advance_backfill(
        &self,
        program: &str,
        cursor: &BackfillCursor,
    ) -> Result<(), sqlx_core::Error> {
        query(
            "INSERT INTO chain_indexer.backfill_cursors AS current
                 (network, program, checkpoint, scan_head, scan_before, revision)
             VALUES ($1, $2, $3, $4, $5, $6 + 1::bigint)
             ON CONFLICT (network, program) DO UPDATE
             SET checkpoint = EXCLUDED.checkpoint, scan_head = EXCLUDED.scan_head,
                 scan_before = EXCLUDED.scan_before, revision = EXCLUDED.revision
             WHERE current.revision = $6",
        )
        .bind(self.network)
        .bind(program)
        .bind(&cursor.checkpoint)
        .bind(&cursor.head)
        .bind(&cursor.before)
        .bind(cursor.revision)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    pub async fn stage(&self, events: &[ChainEvent]) -> Result<(), Error> {
        if events.is_empty() {
            return Ok(());
        }
        let mut tx = self.db.begin().await?;
        for event in events {
            let (signature, slot) = event.transaction();
            let slot: i64 = slot.parse()?;
            query(
                "INSERT INTO chain_indexer.observations (network, signature, slot)
                 VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            )
            .bind(self.network)
            .bind(signature)
            .bind(slot)
            .execute(&mut *tx)
            .await?;
            let event_id = event.event_id();
            let body = serde_json::to_string(event)?;
            let inserted = query(
                "INSERT INTO chain_indexer.events (network, signature, slot, event_id, body)
                 VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
            )
            .bind(self.network)
            .bind(signature)
            .bind(slot)
            .bind(&event_id)
            .bind(&body)
            .execute(&mut *tx)
            .await?;
            if inserted.rows_affected() == 1 {
                query(
                    "UPDATE chain_indexer.observations SET complete = false, next_check = now()
                     WHERE network = $1 AND signature = $2 AND slot = $3",
                )
                .bind(self.network)
                .bind(signature)
                .bind(slot)
                .execute(&mut *tx)
                .await?;
            } else {
                let (stored,): (String,) = query_as(
                    "SELECT body FROM chain_indexer.events
                     WHERE network = $1 AND signature = $2 AND slot = $3 AND event_id = $4",
                )
                .bind(self.network)
                .bind(signature)
                .bind(slot)
                .bind(&event_id)
                .fetch_one(&mut *tx)
                .await?;
                if stored != body {
                    return Err("conflicting observation for the same chain event".into());
                }
            }
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn claim_observation(&self) -> Result<Option<(String, i64)>, sqlx_core::Error> {
        query_as(
            "WITH due AS (
                 SELECT signature, slot FROM chain_indexer.observations
                 WHERE network = $1 AND NOT complete AND next_check <= now()
                 ORDER BY next_check, signature, slot FOR UPDATE SKIP LOCKED LIMIT 1
             )
             UPDATE chain_indexer.observations AS observation
             SET next_check = now() + interval '15 seconds'
             FROM due WHERE observation.network = $1
                AND observation.signature = due.signature AND observation.slot = due.slot
             RETURNING observation.signature, observation.slot",
        )
        .bind(self.network)
        .fetch_optional(&self.db)
        .await
    }

    pub async fn publish(
        &self,
        signature: &str,
        slot: i64,
        commitments: &[&str],
        complete: bool,
    ) -> Result<(), sqlx_core::Error> {
        let mut tx = self.db.begin().await?;
        let pending = query(
            "SELECT slot FROM chain_indexer.observations
             WHERE network = $1 AND signature = $2 AND slot = $3 AND NOT complete FOR UPDATE",
        )
        .bind(self.network)
        .bind(signature)
        .bind(slot)
        .fetch_optional(&mut *tx)
        .await?;
        if pending.is_none() {
            return tx.commit().await;
        }
        query(
            "INSERT INTO chain_indexer.deliveries (consumer, network, event_id, commitment, body)
             SELECT consumer, network, event_id, commitment,
                    json_build_object('commitment', commitment, 'event', body::json)::text
             FROM chain_indexer.events
             CROSS JOIN unnest($4::text[]) AS targets(consumer)
             CROSS JOIN unnest($5::text[]) AS statuses(commitment)
             WHERE network = $1 AND signature = $2 AND slot = $3
               AND (
                   body::json->>'type' <> 'policy_account_changed'
                   OR (consumer = 'agent-control' AND commitment = 'finalized')
               )
             ON CONFLICT DO NOTHING",
        )
        .bind(self.network)
        .bind(signature)
        .bind(slot)
        .bind(CONSUMERS.as_slice())
        .bind(commitments)
        .execute(&mut *tx)
        .await?;
        if complete {
            query(
                "UPDATE chain_indexer.observations SET complete = true
                 WHERE network = $1 AND signature = $2 AND slot = $3",
            )
            .bind(self.network)
            .bind(signature)
            .bind(slot)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }

    pub async fn claim_delivery(&self) -> Result<Option<Delivery>, sqlx_core::Error> {
        let row: Option<(String, String, String, String, i64)> = query_as(
            "WITH due AS (
                SELECT candidate.consumer, candidate.event_id, candidate.commitment
                FROM chain_indexer.deliveries AS candidate
                WHERE candidate.network = $1 AND candidate.delivered_at IS NULL
                  AND candidate.next_attempt <= now()
                  AND (candidate.commitment = 'confirmed' OR NOT EXISTS (
                      SELECT 1 FROM chain_indexer.deliveries AS earlier
                      WHERE earlier.consumer = candidate.consumer AND earlier.network = candidate.network
                        AND earlier.event_id = candidate.event_id AND earlier.commitment = 'confirmed'
                        AND earlier.delivered_at IS NULL
                  ))
                ORDER BY candidate.next_attempt, candidate.consumer, candidate.event_id
                FOR UPDATE OF candidate SKIP LOCKED LIMIT 1
             )
             UPDATE chain_indexer.deliveries AS job
             SET next_attempt = now() + interval '30 seconds', attempts = job.attempts + 1
             FROM due WHERE job.network = $1 AND job.consumer = due.consumer
                AND job.event_id = due.event_id AND job.commitment = due.commitment
             RETURNING job.consumer, job.event_id, job.commitment, job.body, job.attempts",
        )
        .bind(self.network)
        .fetch_optional(&self.db).await?;
        Ok(
            row.map(|(consumer, event_id, commitment, body, attempt)| Delivery {
                consumer,
                event_id,
                commitment,
                body,
                attempt,
            }),
        )
    }

    pub async fn finish(
        &self,
        delivery: &Delivery,
        successful: bool,
    ) -> Result<(), sqlx_core::Error> {
        let backoff_seconds = (1_i32 << delivery.attempt.clamp(1, 9)) * 2;
        query(
            "UPDATE chain_indexer.deliveries
             SET delivered_at = CASE WHEN $6 THEN now() ELSE NULL END,
                 next_attempt = now() + make_interval(secs => $7)
             WHERE consumer = $1 AND network = $2 AND event_id = $3 AND commitment = $4
               AND attempts = $5 AND delivered_at IS NULL",
        )
        .bind(&delivery.consumer)
        .bind(self.network)
        .bind(&delivery.event_id)
        .bind(&delivery.commitment)
        .bind(delivery.attempt)
        .bind(successful)
        .bind(f64::from(backoff_seconds))
        .execute(&self.db)
        .await?;
        Ok(())
    }
}

pub struct Delivery {
    pub consumer: String,
    pub event_id: String,
    pub commitment: String,
    pub body: String,
    pub attempt: i64,
}
