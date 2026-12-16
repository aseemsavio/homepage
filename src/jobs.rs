//! Durable Postgres-backed background job queue.
//!
//! Jobs exist so import commits and post-import metadata enrichment never run
//! inside the HTTP request timeout and survive a process restart. Claims use
//! `FOR UPDATE SKIP LOCKED`, so multiple linq instances can share one queue.

use sqlx::{PgPool, Postgres, Transaction};
use std::time::Duration;
use tracing::Instrument;
use uuid::Uuid;

use crate::auth::AppState;

pub const KIND_IMPORT: &str = "import_commit";
pub const KIND_METADATA: &str = "metadata_fetch";

const STALE_LEASE_SECS: i64 = 600;

pub async fn enqueue_tx(
    tx: &mut Transaction<'_, Postgres>,
    kind: &str,
    payload: serde_json::Value,
    owner_id: Uuid,
    dedupe_key: Option<&str>,
    max_attempts: i32,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
        INSERT INTO jobs (id, kind, payload, owner_id, dedupe_key, max_attempts)
        VALUES (gen_random_uuid(), $1, $2, $3, $4, $5)
        ON CONFLICT DO NOTHING
        "#,
    )
    .bind(kind)
    .bind(payload)
    .bind(owner_id)
    .bind(dedupe_key)
    .bind(max_attempts)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
struct ClaimedJob {
    id: Uuid,
    kind: String,
    payload: serde_json::Value,
    owner_id: Option<Uuid>,
    attempts: i32,
    max_attempts: i32,
}

async fn claim_job(
    pool: &PgPool,
    worker_id: &str,
    kinds: &[&str],
) -> Result<Option<ClaimedJob>, sqlx::Error> {
    let kinds: Vec<String> = kinds.iter().map(|s| s.to_string()).collect();
    sqlx::query_as::<_, ClaimedJob>(
        r#"
        WITH next AS (
            SELECT id FROM jobs
            WHERE kind = ANY($1::text[])
              AND (
                (status = 'queued' AND run_after <= now())
                OR (status = 'running' AND locked_at < now() - make_interval(secs => $3))
              )
            ORDER BY created_at
            LIMIT 1
            FOR UPDATE SKIP LOCKED
        )
        UPDATE jobs j
        SET status = 'running',
            attempts = j.attempts + 1,
            locked_at = now(),
            locked_by = $2,
            updated_at = now()
        FROM next
        WHERE j.id = next.id
        RETURNING j.id, j.kind, j.payload, j.owner_id, j.attempts, j.max_attempts
        "#,
    )
    .bind(&kinds)
    .bind(worker_id)
    .bind(STALE_LEASE_SECS as f64)
    .fetch_optional(pool)
    .await
}

fn retry_delay_secs(attempts: i32) -> i64 {
    match attempts {
        0..=1 => 30,
        2 => 120,
        3 => 600,
        _ => 1800,
    }
}

async fn complete_job(pool: &PgPool, job_id: Uuid, worker_id: &str) {
    let _ = sqlx::query(
        "UPDATE jobs SET status='done', locked_at=NULL, locked_by=NULL, last_error=NULL, updated_at=now() WHERE id=$1 AND locked_by=$2",
    )
    .bind(job_id)
    .bind(worker_id)
    .execute(pool)
    .await;
}

async fn fail_or_retry_job(pool: &PgPool, job: &ClaimedJob, worker_id: &str, error: &str) {
    let safe_error: String = error.chars().take(200).collect();
    if job.attempts >= job.max_attempts {
        let _ = sqlx::query(
            "UPDATE jobs SET status='failed', locked_at=NULL, locked_by=NULL, last_error=$3, updated_at=now() WHERE id=$1 AND locked_by=$2",
        )
        .bind(job.id)
        .bind(worker_id)
        .bind(&safe_error)
        .execute(pool)
        .await;
        if job.kind == KIND_IMPORT {
            crate::imports::mark_import_job_failed(pool, &job.payload).await;
        }
    } else {
        let delay = retry_delay_secs(job.attempts);
        let _ = sqlx::query(
            "UPDATE jobs SET status='queued', run_after=now() + make_interval(secs => $3), locked_at=NULL, locked_by=NULL, last_error=$4, updated_at=now() WHERE id=$1 AND locked_by=$2",
        )
        .bind(job.id)
        .bind(worker_id)
        .bind(delay as f64)
        .bind(&safe_error)
        .execute(pool)
        .await;
    }
}

async fn dispatch(state: &AppState, job: &ClaimedJob) -> Result<(), String> {
    if job.attempts > job.max_attempts {
        return Err("job attempts exhausted".into());
    }
    match job.kind.as_str() {
        KIND_IMPORT => {
            let import_id = job
                .payload
                .get("import_id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok())
                .ok_or_else(|| "invalid import job payload".to_string())?;
            crate::imports::execute_import_job(state, import_id).await
        }
        KIND_METADATA => {
            let item_id = job
                .payload
                .get("item_id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok())
                .ok_or_else(|| "invalid metadata job payload".to_string())?;
            let link_id = job
                .payload
                .get("link_id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok())
                .ok_or_else(|| "invalid metadata job payload".to_string())?;
            let owner_id = job
                .owner_id
                .ok_or_else(|| "metadata job missing owner".to_string())?;
            crate::imports::execute_metadata_job(state, owner_id, item_id, link_id).await
        }
        _ => Err("unknown job kind".into()),
    }
}

async fn worker_loop(
    state: AppState,
    worker_id: String,
    kinds: Vec<&'static str>,
    poll: Duration,
    pace: Duration,
) {
    loop {
        match claim_job(&state.pool, &worker_id, &kinds).await {
            Ok(Some(job)) => {
                let span = tracing::info_span!(
                    "background.job",
                    kind = %job.kind,
                    attempts = job.attempts,
                    max_attempts = job.max_attempts
                );
                let result = dispatch(&state, &job).instrument(span).await;
                match result {
                    Ok(()) => complete_job(&state.pool, job.id, &worker_id).await,
                    Err(err) => {
                        tracing::warn!(kind = %job.kind, attempts = job.attempts, error = %err, "background job failed");
                        fail_or_retry_job(&state.pool, &job, &worker_id, &err).await;
                    }
                }
                if !pace.is_zero() {
                    tokio::time::sleep(pace).await;
                }
            }
            Ok(None) => tokio::time::sleep(poll).await,
            Err(err) => {
                tracing::error!(error = %err, "background job claim failed");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

pub fn spawn_workers(state: AppState) {
    let import_state = state.clone();
    tokio::spawn(async move {
        let id = format!("import-{}", Uuid::new_v4());
        worker_loop(
            import_state,
            id,
            vec![KIND_IMPORT],
            Duration::from_millis(250),
            Duration::from_millis(0),
        )
        .await;
    });
    let metadata_state = state.clone();
    let pace_ms = metadata_state.config.metadata_fetch_interval_ms;
    tokio::spawn(async move {
        let id = format!("metadata-{}", Uuid::new_v4());
        worker_loop(
            metadata_state,
            id,
            vec![KIND_METADATA],
            Duration::from_millis(500),
            Duration::from_millis(pace_ms),
        )
        .await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_backoff_is_bounded_and_increasing() {
        assert_eq!(retry_delay_secs(1), 30);
        assert_eq!(retry_delay_secs(2), 120);
        assert_eq!(retry_delay_secs(3), 600);
        assert_eq!(retry_delay_secs(4), 1800);
        assert!(retry_delay_secs(10) <= 1800);
    }
}
