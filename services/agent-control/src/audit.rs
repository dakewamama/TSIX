use std::io;

use sha2::{Digest, Sha256};
use sqlx_core::{query::query, query_as::query_as, transaction::Transaction};
use sqlx_postgres::{PgPool, Postgres};

const GENESIS: [u8; 32] = [0; 32];

struct Entry<'a> {
    organization: &'a str,
    sequence: i64,
    agent: Option<&'a str>,
    occurred_at_ms: i64,
    kind: &'a str,
    evidence: &'a str,
    previous: &'a [u8],
}

impl Entry<'_> {
    fn hash(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"tsix-agent-audit-v1");
        hash.update(self.sequence.to_be_bytes());
        hash.update(self.occurred_at_ms.to_be_bytes());
        hash.update(self.previous);
        hash.update([u8::from(self.agent.is_some())]);
        for field in [
            self.organization,
            self.agent.unwrap_or_default(),
            self.kind,
            self.evidence,
        ] {
            hash.update((field.len() as u64).to_be_bytes());
            hash.update(field.as_bytes());
        }
        hash.finalize().into()
    }
}

pub async fn append(
    tx: &mut Transaction<'_, Postgres>,
    organization: &str,
    agent: Option<&str>,
    kind: &str,
    evidence: &str,
) -> Result<(), sqlx_core::Error> {
    // A lock on the organization serializes its writers without blocking FK checks.
    query("SELECT id FROM agent_control.organizations WHERE id = $1 FOR NO KEY UPDATE")
        .bind(organization)
        .fetch_one(&mut **tx)
        .await?;
    let head: Option<(i64, Vec<u8>)> = query_as(
        "SELECT sequence, entry_hash FROM agent_control.audit_heads WHERE organization_id = $1",
    )
    .bind(organization)
    .fetch_optional(&mut **tx)
    .await?;
    let (sequence, previous) = head.unwrap_or_else(|| (0, GENESIS.to_vec()));
    let sequence = sequence
        .checked_add(1)
        .ok_or(sqlx_core::Error::Protocol("audit sequence overflow".into()))?;
    let (occurred_at_ms,): (i64,) =
        query_as("SELECT floor(extract(epoch FROM clock_timestamp()) * 1000)::bigint")
            .fetch_one(&mut **tx)
            .await?;
    let entry = Entry {
        organization,
        sequence,
        agent,
        occurred_at_ms,
        kind,
        evidence,
        previous: &previous,
    };
    let hash = entry.hash();

    query(
        "INSERT INTO agent_control.audit_events
          (organization_id, sequence, agent_id, occurred_at_ms, kind, evidence, previous_hash, entry_hash)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(organization)
    .bind(sequence)
    .bind(agent)
    .bind(occurred_at_ms)
    .bind(kind)
    .bind(evidence)
    .bind(&previous)
    .bind(hash.as_slice())
    .execute(&mut **tx)
    .await?;
    query(
        "INSERT INTO agent_control.audit_heads (organization_id, sequence, entry_hash)
         VALUES ($1, $2, $3) ON CONFLICT (organization_id)
         DO UPDATE SET sequence = EXCLUDED.sequence, entry_hash = EXCLUDED.entry_hash",
    )
    .bind(organization)
    .bind(sequence)
    .bind(hash.as_slice())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

type StoredEvent = (i64, Option<String>, i64, String, String, Vec<u8>, Vec<u8>);

pub async fn verify(db: &PgPool, organization: &str) -> Result<i64, Box<dyn std::error::Error>> {
    let mut tx = db.begin().await?;
    query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let known = query("SELECT id FROM agent_control.organizations WHERE id = $1")
        .bind(organization)
        .fetch_optional(&mut *tx)
        .await?;
    if known.is_none() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "organization is unknown").into());
    }
    let head: Option<(i64, Vec<u8>)> = query_as(
        "SELECT sequence, entry_hash FROM agent_control.audit_heads WHERE organization_id = $1",
    )
    .bind(organization)
    .fetch_optional(&mut *tx)
    .await?;
    let mut verified = 0_i64;
    let mut previous = GENESIS;
    loop {
        let rows: Vec<StoredEvent> = query_as(
            "SELECT sequence, agent_id, occurred_at_ms, kind, evidence, previous_hash, entry_hash
             FROM agent_control.audit_events
             WHERE organization_id = $1 AND sequence > $2 ORDER BY sequence LIMIT 256",
        )
        .bind(organization)
        .bind(verified)
        .fetch_all(&mut *tx)
        .await?;
        if rows.is_empty() {
            break;
        }
        for (sequence, agent, occurred_at_ms, kind, evidence, stored_previous, stored_hash) in rows
        {
            let entry = Entry {
                organization,
                sequence,
                agent: agent.as_deref(),
                occurred_at_ms,
                kind: &kind,
                evidence: &evidence,
                previous: &previous,
            };
            let hash = entry.hash();
            if verified.checked_add(1) != Some(sequence)
                || stored_previous != previous
                || stored_hash != hash
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid audit entry at sequence {sequence}"),
                )
                .into());
            }
            verified = sequence;
            previous = hash;
        }
    }
    let (sequence, hash) = head.unwrap_or_else(|| (0, GENESIS.to_vec()));
    if sequence != verified || hash != previous {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "audit head does not match the event chain",
        )
        .into());
    }
    tx.commit().await?;
    Ok(verified)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx_core::migrate::Migrator;
    use sqlx_postgres::PgPoolOptions;
    use std::{
        env,
        path::Path,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[tokio::test]
    #[ignore = "requires AGENT_CONTROL_TEST_DATABASE_URL pointing to a dedicated test database"]
    async fn audit_verifier_detects_a_tampered_row() {
        let url = env::var("AGENT_CONTROL_TEST_DATABASE_URL").unwrap();
        let db = PgPoolOptions::new().connect(&url).await.unwrap();
        Migrator::new(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/migrations"
        )))
        .await
        .unwrap()
        .run(&db)
        .await
        .unwrap();
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let org = format!("audit-test-{nonce}");
        let mut tx = db.begin().await.unwrap();
        query("INSERT INTO agent_control.organizations (id) VALUES ($1)")
            .bind(&org)
            .execute(&mut *tx)
            .await
            .unwrap();
        for (kind, evidence) in [
            (
                "policy_decision",
                r#"{"policy_version":1,"decision_reason":"within_limit"}"#,
            ),
            ("approval_recorded", r#"{"approval_id":"approval-test"}"#),
            ("settlement_observed", r#"{"receipt_id":"receipt-test"}"#),
            (
                "allowance_changed",
                r#"{"amount":"1000","asset":"7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3","network":"solana-devnet"}"#,
            ),
        ] {
            append(&mut tx, &org, None, kind, evidence).await.unwrap();
        }
        tx.commit().await.unwrap();
        assert_eq!(verify(&db, &org).await.unwrap(), 4);

        let update = "UPDATE agent_control.audit_events SET evidence = '{}' WHERE organization_id = $1 AND sequence = 2";
        let denied = query(update).bind(&org).execute(&db).await.unwrap_err();
        assert_eq!(
            denied.as_database_error().unwrap().code().as_deref(),
            Some("55000")
        );

        let mut tx = db.begin().await.unwrap();
        query(
            "ALTER TABLE agent_control.audit_events DISABLE TRIGGER audit_events_no_row_mutation",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        query(update).bind(&org).execute(&mut *tx).await.unwrap();
        query("ALTER TABLE agent_control.audit_events ENABLE TRIGGER audit_events_no_row_mutation")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();

        assert_eq!(
            verify(&db, &org).await.unwrap_err().to_string(),
            "invalid audit entry at sequence 2"
        );
    }
}
