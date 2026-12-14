use sqlx::{postgres::PgPoolOptions, PgPool};
use std::time::Duration;

pub async fn init_pool(database_url: &str, disable_auth: bool) -> Result<PgPool, sqlx::Error> {
    for i in 0..30 {
        match PgPoolOptions::new()
            .max_connections(10)
            // Fail fast instead of letting requests queue behind a saturated
            // pool for the full 30s request timeout.
            .acquire_timeout(Duration::from_secs(5))
            .connect(database_url)
            .await
        {
            Ok(pool) => {
                // Versioned, forward-only, idempotent migrations (sqlx). 0001 is IF NOT EXISTS
                // based, so databases created by the old startup schema upgrade in place.
                sqlx::migrate!("./migrations").run(&pool).await?;
                if disable_auth {
                    let _ = ensure_dev_user(&pool).await;
                }
                return Ok(pool);
            }
            Err(e) => {
                if i == 29 {
                    return Err(e);
                }
                tracing::warn!(attempt = i + 1, error = %e, "waiting for postgres");
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        }
    }
    unreachable!()
}

async fn ensure_dev_user(pool: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO users (id, oidc_sub, email, display_name, is_admin, can_impersonate)
           VALUES (gen_random_uuid(), 'dev-user', 'dev@localhost', 'Dev User', true, true)
           ON CONFLICT (oidc_sub) DO UPDATE SET is_admin = excluded.is_admin, can_impersonate = excluded.can_impersonate"#
    ).execute(pool).await?;
    Ok(())
}
