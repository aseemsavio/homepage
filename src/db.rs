use sqlx::{PgPool, postgres::PgPoolOptions};

pub async fn init_pool(database_url: &str) -> Result<PgPool, sqlx::Error> {
    for i in 0..30 {
        match PgPoolOptions::new().max_connections(10).connect(database_url).await {
            Ok(pool) => {
                ensure_schema(&pool).await?;
                // ensure default dev user if auth disabled (for local testing without Zitadel)
                let _ = ensure_dev_user(&pool).await;
                return Ok(pool);
            }
            Err(e) => {
                if i == 29 { return Err(e); }
                eprintln!("[db] waiting for postgres... ({}) attempt {}", e, i + 1);
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
        }
    }
    unreachable!()
}

async fn ensure_schema(pool: &PgPool) -> Result<(), sqlx::Error> {
    let ddl = include_str!("schema.sql");
    // Run statements split on ;
    // sqlx doesn't allow multi-statement execute easily with simple_query, so use simple_query.
    // Split handling: use sqlx::raw_sql if available via query with multiple statements requires simple protocol.
    // Fallback: execute each non-empty statement trimmed.
    for stmt in ddl.split(';') {
        let s = stmt.trim();
        if s.is_empty() { continue; }
        // skip comment-only lines
        if s.lines().all(|l| l.trim().is_empty() || l.trim().starts_with("--")) { continue; }
        sqlx::query(s).execute(pool).await?;
    }
    Ok(())
}

async fn ensure_dev_user(pool: &PgPool) -> Result<(), sqlx::Error> {
    // Only create dev user; App will resolve dev user when DISABLE_AUTH=true. Harmless if not used.
    sqlx::query(
        r#"INSERT INTO users (id, oidc_sub, email, display_name, is_admin)
           VALUES (gen_random_uuid(), 'dev-user', 'dev@localhost', 'Dev User', true)
           ON CONFLICT (oidc_sub) DO UPDATE SET is_admin = excluded.is_admin"#
    ).execute(pool).await?;
    Ok(())
}
