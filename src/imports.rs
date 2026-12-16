//! Import API, duplicate review staging, durable commit worker and post-import
//! metadata enrichment.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::auth::{AppState, AuthUser};
use crate::import_parse::{
    clean_tags, dedupe_url_key, parse_import, ImportFormat, ParseError, ParsedBookmark,
};
use crate::jobs;

#[derive(Debug, Deserialize)]
pub struct ImportUploadQuery {
    pub filename: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ImportGetQuery {
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub filter: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ImportCommitInput {
    pub default_duplicate_action: Option<String>,
    #[serde(default)]
    pub decisions: Vec<ImportDecision>,
}

#[derive(Debug, Deserialize)]
pub struct ImportDecision {
    pub row_id: Uuid,
    pub action: String,
}

#[derive(Debug, Clone, Deserialize)]
struct StoredLink {
    url: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    sort_order: i32,
}

#[derive(Debug, Clone, FromRow)]
struct StagedRow {
    id: Uuid,
    row_number: i32,
    title: String,
    url: String,
    raw_url: Option<String>,
    description: Option<String>,
    folder_path: String,
    icon: Option<String>,
    color: Option<String>,
    item_type: Option<String>,
    tags: Vec<String>,
    links: serde_json::Value,
    added_at: Option<OffsetDateTime>,
    modified_at: Option<OffsetDateTime>,
    is_unread: bool,
    is_archived: bool,
    is_favorite: bool,
    is_reading_list: bool,
    duplicate_kind: Option<String>,
    duplicate_item_id: Option<Uuid>,
    duplicate_link_id: Option<Uuid>,
    duplicate_row_id: Option<Uuid>,
    duplicate_title: Option<String>,
    action: Option<String>,
    status: String,
    item_id: Option<Uuid>,
    error: Option<String>,
    processed_at: Option<OffsetDateTime>,
}

fn fmt_time(t: &OffsetDateTime) -> String {
    t.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

fn fmt_opt_time(t: Option<OffsetDateTime>) -> Option<String> {
    t.map(|v| fmt_time(&v))
}

fn json_error(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        Json(json!({"error": code, "error_description": message})),
    )
        .into_response()
}

fn parse_error_response(e: ParseError) -> Response {
    let status = match e {
        ParseError::TooManyItems(_) => StatusCode::PAYLOAD_TOO_LARGE,
        ParseError::EmptyFile | ParseError::UnsupportedFormat(_) | ParseError::Invalid(_) => {
            StatusCode::BAD_REQUEST
        }
    };
    json_error(status, e.code(), &e.message())
}

fn parse_duplicate_action(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "skip" => Some("skip"),
        "replace" => Some("replace"),
        "merge" => Some("merge"),
        "import_anyway" | "import" => Some("import_anyway"),
        _ => None,
    }
}

fn sanitize_filename(raw: Option<String>) -> Option<String> {
    let value = raw?;
    let base = value.rsplit(['/', '\\']).next().unwrap_or(&value);
    let cleaned: String = base.chars().filter(|c| !c.is_control()).take(200).collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn links_json(row: &ParsedBookmark) -> serde_json::Value {
    serde_json::Value::Array(
        row.links
            .iter()
            .map(|l| {
                json!({
                    "url": l.url,
                    "label": l.label,
                    "icon": l.icon,
                    "tags": l.tags,
                    "sort_order": l.sort_order,
                })
            })
            .collect(),
    )
}

#[derive(Debug, Clone)]
struct ExistingTarget {
    item_id: Uuid,
    link_id: Uuid,
    title: String,
}

#[derive(Debug, FromRow)]
struct ExistingLinkRow {
    link_id: Uuid,
    item_id: Uuid,
    url: String,
    title: String,
}

#[derive(Debug, FromRow)]
struct SummaryRow {
    id: Uuid,
    format: String,
    filename: Option<String>,
    status: String,
    default_duplicate_action: Option<String>,
    last_error: Option<String>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    completed_at: Option<OffsetDateTime>,
    total_rows: i64,
    valid_rows: i64,
    error_count: i64,
    duplicate_count: i64,
    exact_duplicates: i64,
    normalized_duplicates: i64,
    within_file_duplicates: i64,
    imported_count: i64,
    skipped_count: i64,
    replaced_count: i64,
    merged_count: i64,
}

fn summary_to_json(s: &SummaryRow) -> serde_json::Value {
    json!({
        "id": s.id,
        "format": s.format,
        "filename": s.filename,
        "status": s.status,
        "default_duplicate_action": s.default_duplicate_action,
        "last_error": s.last_error,
        "created_at": fmt_time(&s.created_at),
        "updated_at": fmt_time(&s.updated_at),
        "completed_at": fmt_opt_time(s.completed_at),
        "total_rows": s.total_rows,
        "valid_rows": s.valid_rows,
        "error_count": s.error_count,
        "duplicate_count": s.duplicate_count,
        "exact_duplicates": s.exact_duplicates,
        "normalized_duplicates": s.normalized_duplicates,
        "within_file_duplicates": s.within_file_duplicates,
        "imported_count": s.imported_count,
        "skipped_count": s.skipped_count,
        "replaced_count": s.replaced_count,
        "merged_count": s.merged_count,
    })
}

async fn load_import_summary(
    pool: &PgPool,
    owner_id: Uuid,
    import_id: Uuid,
) -> Result<Option<serde_json::Value>, sqlx::Error> {
    let row = sqlx::query_as::<_, SummaryRow>(
        r#"
        SELECT i.id, i.format, i.filename, i.status, i.default_duplicate_action,
               i.last_error, i.created_at, i.updated_at, i.completed_at,
               count(r.*)::bigint AS total_rows,
               count(r.*) FILTER (WHERE r.status <> 'error' AND r.error IS NULL)::bigint AS valid_rows,
               count(r.*) FILTER (WHERE r.status = 'error' OR r.error IS NOT NULL)::bigint AS error_count,
               count(r.*) FILTER (WHERE r.duplicate_kind IS NOT NULL)::bigint AS duplicate_count,
               count(r.*) FILTER (WHERE r.duplicate_kind = 'exact')::bigint AS exact_duplicates,
               count(r.*) FILTER (WHERE r.duplicate_kind = 'normalized')::bigint AS normalized_duplicates,
               count(r.*) FILTER (WHERE r.duplicate_kind = 'within_file')::bigint AS within_file_duplicates,
               count(r.*) FILTER (WHERE r.status = 'imported')::bigint AS imported_count,
               count(r.*) FILTER (WHERE r.status = 'skipped')::bigint AS skipped_count,
               count(r.*) FILTER (WHERE r.status = 'replaced')::bigint AS replaced_count,
               count(r.*) FILTER (WHERE r.status = 'merged')::bigint AS merged_count
        FROM imports i
        LEFT JOIN import_rows r ON r.import_id = i.id
        WHERE i.id = $1 AND i.owner_id = $2
        GROUP BY i.id
        "#,
    )
    .bind(import_id)
    .bind(owner_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(summary_to_json))
}

fn staged_row_to_json(r: &StagedRow) -> serde_json::Value {
    let duplicate = r.duplicate_kind.as_ref().map(|kind| {
        json!({
            "kind": kind,
            "item_id": r.duplicate_item_id,
            "row_id": r.duplicate_row_id,
            "title": r.duplicate_title,
        })
    });
    json!({
        "id": r.id,
        "row_number": r.row_number,
        "title": r.title,
        "url": r.url,
        "raw_url": r.raw_url,
        "description": r.description,
        "folder_path": if r.folder_path.is_empty() { None } else { Some(r.folder_path.as_str()) },
        "icon": r.icon,
        "color": r.color,
        "type": r.item_type,
        "tags": r.tags,
        "added_at": fmt_opt_time(r.added_at),
        "modified_at": fmt_opt_time(r.modified_at),
        "is_unread": r.is_unread,
        "is_archived": r.is_archived,
        "is_favorite": r.is_favorite,
        "is_reading_list": r.is_reading_list,
        "duplicate": duplicate,
        "action": r.action,
        "status": r.status,
        "item_id": r.item_id,
        "error": r.error,
        "processed_at": fmt_opt_time(r.processed_at),
    })
}

pub async fn h_import_upload(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Query(q): Query<ImportUploadQuery>,
    body: Bytes,
) -> Response {
    let owner = auth.effective_user_id;
    let max_bytes = state.config.import_max_file_bytes;
    if body.len() > max_bytes {
        return json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "file_too_large",
            &format!(
                "import files are limited to {} MiB",
                max_bytes / (1024 * 1024)
            ),
        );
    }
    // Cheap pre-check before doing CPU work on a large upload. The transaction
    // below re-checks under an advisory lock so concurrent uploads still race safely.
    let pre_active: Result<Option<Uuid>, _> = sqlx::query_scalar(
        "SELECT id FROM imports WHERE owner_id=$1 AND status IN ('pending_review','processing') ORDER BY created_at DESC LIMIT 1",
    )
    .bind(owner)
    .fetch_optional(&state.pool)
    .await;
    if let Ok(Some(import_id)) = pre_active {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "import_in_progress",
                "error_description": "finish or cancel the current import before starting another",
                "import_id": import_id,
            })),
        )
            .into_response();
    }
    let pre_recent: Result<i64, _> = sqlx::query_scalar(
        "SELECT count(*) FROM imports WHERE owner_id=$1 AND created_at > now() - interval '1 hour'",
    )
    .bind(owner)
    .fetch_one(&state.pool)
    .await;
    if let Ok(count) = pre_recent {
        if count >= state.config.import_rate_limit_per_hour {
            return json_error(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                &format!(
                    "import limit is {} per hour",
                    state.config.import_rate_limit_per_hour
                ),
            );
        }
    }
    let outcome = match parse_import(&body, state.config.import_max_items) {
        Ok(o) => o,
        Err(e) => return parse_error_response(e),
    };
    let filename = sanitize_filename(q.filename);
    let mut tx = match state.pool.begin().await {
        Ok(t) => t,
        Err(e) => {
            tracing::error!(error = %e, "import upload begin failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    };
    if let Err(e) = sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("imports:{owner}"))
        .execute(&mut *tx)
        .await
    {
        tracing::error!(error = %e, "import upload lock failed");
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        );
    }

    // Opportunistic housekeeping keeps old staged rows bounded.
    let _ = sqlx::query(
        "DELETE FROM imports WHERE owner_id=$1 AND status IN ('completed','failed','cancelled') AND created_at < now() - interval '7 days'",
    )
    .bind(owner)
    .execute(&mut *tx)
    .await;

    let active: Result<Option<Uuid>, _> = sqlx::query_scalar(
        "SELECT id FROM imports WHERE owner_id=$1 AND status IN ('pending_review','processing') ORDER BY created_at DESC LIMIT 1",
    )
    .bind(owner)
    .fetch_optional(&mut *tx)
    .await;
    match active {
        Ok(Some(import_id)) => {
            let _ = tx.rollback().await;
            return (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "import_in_progress",
                    "error_description": "finish or cancel the current import before starting another",
                    "import_id": import_id,
                })),
            )
                .into_response();
        }
        Ok(None) => {}
        Err(e) => {
            tracing::error!(error = %e, "import active check failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    }

    let recent: Result<i64, _> = sqlx::query_scalar(
        "SELECT count(*) FROM imports WHERE owner_id=$1 AND created_at > now() - interval '1 hour'",
    )
    .bind(owner)
    .fetch_one(&mut *tx)
    .await;
    match recent {
        Ok(count) if count >= state.config.import_rate_limit_per_hour => {
            let _ = tx.rollback().await;
            return json_error(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                &format!(
                    "import limit is {} per hour",
                    state.config.import_rate_limit_per_hour
                ),
            );
        }
        Ok(_) => {}
        Err(e) => {
            tracing::error!(error = %e, "import rate check failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    }

    let existing = sqlx::query_as::<_, ExistingLinkRow>(
        r#"SELECT l.id AS link_id, l.item_id, l.url, i.title
           FROM item_links l JOIN items i ON i.id = l.item_id
           WHERE i.owner_id = $1"#,
    )
    .bind(owner)
    .fetch_all(&mut *tx)
    .await;
    let existing = match existing {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!(error = %e, "import existing link scan failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    };
    let mut exact_map: std::collections::HashMap<String, ExistingTarget> =
        std::collections::HashMap::new();
    let mut canonical_map: std::collections::HashMap<String, ExistingTarget> =
        std::collections::HashMap::new();
    for l in existing {
        let target = ExistingTarget {
            item_id: l.item_id,
            link_id: l.link_id,
            title: l.title,
        };
        exact_map
            .entry(l.url.clone())
            .or_insert_with(|| target.clone());
        canonical_map
            .entry(dedupe_url_key(&l.url))
            .or_insert(target);
    }

    let import_id = Uuid::new_v4();
    if let Err(e) = sqlx::query(
        "INSERT INTO imports (id, owner_id, format, filename, status) VALUES ($1,$2,$3,$4,'pending_review')",
    )
    .bind(import_id)
    .bind(owner)
    .bind(outcome.format.as_str())
    .bind(&filename)
    .execute(&mut *tx)
    .await
    {
        let _ = tx.rollback().await;
        if let sqlx::Error::Database(db) = &e {
            if db.code().as_deref() == Some("23505") {
                return json_error(
                    StatusCode::CONFLICT,
                    "import_in_progress",
                    "finish or cancel the current import before starting another",
                );
            }
        }
        tracing::error!(error = %e, "import create failed");
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        );
    }
    let ids: Vec<Uuid> = outcome.rows.iter().map(|_| Uuid::new_v4()).collect();
    let mut within_file: std::collections::HashMap<String, (Uuid, String)> =
        std::collections::HashMap::new();

    for (idx, row) in outcome.rows.into_iter().enumerate() {
        let row_id = ids[idx];
        let mut duplicate_kind: Option<&str> = None;
        let mut duplicate_item_id: Option<Uuid> = None;
        let mut duplicate_link_id: Option<Uuid> = None;
        let mut duplicate_row_id: Option<Uuid> = None;
        let mut duplicate_title: Option<String> = None;
        if row.error.is_none() && !row.url.is_empty() {
            let raw_trim = row.raw_url.as_deref().unwrap_or(&row.url).trim();
            if let Some(t) = exact_map.get(raw_trim) {
                duplicate_kind = Some("exact");
                duplicate_item_id = Some(t.item_id);
                duplicate_link_id = Some(t.link_id);
                duplicate_title = Some(t.title.clone());
            } else {
                let key = dedupe_url_key(&row.url);
                if let Some(t) = canonical_map.get(&key) {
                    duplicate_kind = Some("normalized");
                    duplicate_item_id = Some(t.item_id);
                    duplicate_link_id = Some(t.link_id);
                    duplicate_title = Some(t.title.clone());
                } else if let Some((prev_id, prev_title)) = within_file.get(&key) {
                    duplicate_kind = Some("within_file");
                    duplicate_row_id = Some(*prev_id);
                    duplicate_title = Some(prev_title.clone());
                } else {
                    within_file.insert(key, (row_id, row.title.clone()));
                }
            }
        }
        let status = if row.error.is_some() {
            "error"
        } else {
            "pending"
        };
        let links = links_json(&row);
        if let Err(e) = sqlx::query(
            r#"INSERT INTO import_rows
               (id, import_id, row_number, title, url, raw_url, description, folder_path,
                icon, color, item_type, tags, links, added_at, modified_at,
                is_unread, is_archived, is_favorite, is_reading_list,
                duplicate_kind, duplicate_item_id, duplicate_link_id, duplicate_row_id,
                duplicate_title, status, error)
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26)"#,
        )
        .bind(row_id)
        .bind(import_id)
        .bind(row.row_number as i32)
        .bind(&row.title)
        .bind(&row.url)
        .bind(&row.raw_url)
        .bind(&row.description)
        .bind(&row.folder_path)
        .bind(&row.icon)
        .bind(&row.color)
        .bind(&row.item_type)
        .bind(&row.tags)
        .bind(&links)
        .bind(row.added_at)
        .bind(row.modified_at)
        .bind(row.is_unread)
        .bind(row.is_archived)
        .bind(row.is_favorite)
        .bind(row.is_reading_list)
        .bind(duplicate_kind)
        .bind(duplicate_item_id)
        .bind(duplicate_link_id)
        .bind(duplicate_row_id)
        .bind(&duplicate_title)
        .bind(status)
        .bind(&row.error)
        .execute(&mut *tx)
        .await
        {
            tracing::error!(error = %e, "import row staging failed");
            let _ = tx.rollback().await;
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    }
    if let Err(e) = tx.commit().await {
        tracing::error!(error = %e, "import staging commit failed");
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        );
    }
    state.metrics.inc(
        "imports_total",
        &[("format", outcome.format.as_str()), ("result", "staged")],
    );
    match load_import_summary(&state.pool, owner, import_id).await {
        Ok(Some(summary)) => (
            StatusCode::CREATED,
            [(header::CACHE_CONTROL, "private, no-store")],
            Json(json!({"import": summary})),
        )
            .into_response(),
        Ok(None) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        ),
        Err(e) => {
            tracing::error!(error = %e, "import summary failed");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            )
        }
    }
}

pub async fn h_import_current(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> Response {
    let owner = auth.effective_user_id;
    let row: Result<Option<Uuid>, _> = sqlx::query_scalar(
        "SELECT id FROM imports WHERE owner_id=$1 ORDER BY (status IN ('pending_review','processing')) DESC, created_at DESC LIMIT 1",
    )
    .bind(owner)
    .fetch_optional(&state.pool)
    .await;
    match row {
        Ok(Some(id)) => match load_import_summary(&state.pool, owner, id).await {
            Ok(import) => Json(json!({"import": import})).into_response(),
            Err(e) => {
                tracing::error!(error = %e, "import current failed");
                json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "internal server error",
                )
            }
        },
        Ok(None) => Json(json!({"import": null})).into_response(),
        Err(e) => {
            tracing::error!(error = %e, "import current failed");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            )
        }
    }
}

pub async fn h_import_get(
    Path(id): Path<Uuid>,
    Query(q): Query<ImportGetQuery>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> Response {
    let owner = auth.effective_user_id;
    let summary = match load_import_summary(&state.pool, owner, id).await {
        Ok(Some(s)) => s,
        Ok(None) => return json_error(StatusCode::NOT_FOUND, "not_found", "import not found"),
        Err(e) => {
            tracing::error!(error = %e, "import get failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    };
    let filter = q.filter.unwrap_or_else(|| "all".into());
    if !matches!(filter.as_str(), "all" | "duplicates" | "errors") {
        return json_error(
            StatusCode::BAD_REQUEST,
            "invalid_filter",
            "filter must be all, duplicates or errors",
        );
    }
    let page = q.page.unwrap_or(1).max(1) as i64;
    let page_size = q.page_size.unwrap_or(50).clamp(1, 200) as i64;
    let total: Result<i64, _> = sqlx::query_scalar(
        r#"SELECT count(*) FROM import_rows
           WHERE import_id=$1
             AND ($2='all'
               OR ($2='duplicates' AND duplicate_kind IS NOT NULL)
               OR ($2='errors' AND (status='error' OR error IS NOT NULL)))"#,
    )
    .bind(id)
    .bind(&filter)
    .fetch_one(&state.pool)
    .await;
    let total = match total {
        Ok(t) => t,
        Err(e) => {
            tracing::error!(error = %e, "import row count failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    };
    let offset = (page - 1).saturating_mul(page_size);
    let rows = sqlx::query_as::<_, StagedRow>(
        r#"SELECT id, row_number, title, url, raw_url, description, folder_path, icon, color, item_type, tags, links, added_at, modified_at, is_unread, is_archived, is_favorite, is_reading_list, duplicate_kind, duplicate_item_id, duplicate_link_id, duplicate_row_id, duplicate_title, action, status, item_id, error, processed_at
           FROM import_rows WHERE import_id=$1 AND ($2='all' OR ($2='duplicates' AND duplicate_kind IS NOT NULL) OR ($2='errors' AND (status='error' OR error IS NOT NULL))) ORDER BY row_number LIMIT $3 OFFSET $4"#,
    )
        .bind(id)
        .bind(&filter)
        .bind(page_size)
        .bind(offset)
        .fetch_all(&state.pool)
        .await;
    match rows {
        Ok(rows) => {
            let items: Vec<serde_json::Value> = rows.iter().map(staged_row_to_json).collect();
            let has_more = page.saturating_mul(page_size) < total;
            (
                [(header::CACHE_CONTROL, "private, no-store")],
                Json(json!({
                    "import": summary,
                    "rows": items,
                    "page": page,
                    "page_size": page_size,
                    "total": total,
                    "has_more": has_more,
                })),
            )
                .into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "import rows failed");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            )
        }
    }
}

pub async fn h_import_commit(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<ImportCommitInput>,
) -> Response {
    let owner = auth.effective_user_id;
    let default_action =
        match parse_duplicate_action(input.default_duplicate_action.as_deref().unwrap_or("skip")) {
            Some(a) => a,
            None => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_action",
                    "default_duplicate_action must be skip, replace, merge or import_anyway",
                )
            }
        };
    let mut tx = match state.pool.begin().await {
        Ok(t) => t,
        Err(e) => {
            tracing::error!(error = %e, "import commit begin failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    };
    let status: Result<Option<String>, _> =
        sqlx::query_scalar("SELECT status FROM imports WHERE id=$1 AND owner_id=$2 FOR UPDATE")
            .bind(id)
            .bind(owner)
            .fetch_optional(&mut *tx)
            .await;
    match status {
        Ok(Some(s)) if s == "pending_review" => {}
        Ok(Some(_)) => {
            return json_error(
                StatusCode::CONFLICT,
                "invalid_state",
                "this import is no longer awaiting review",
            )
        }
        Ok(None) => return json_error(StatusCode::NOT_FOUND, "not_found", "import not found"),
        Err(e) => {
            tracing::error!(error = %e, "import commit lock failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    }
    if input.decisions.len() > 100_000 {
        return json_error(
            StatusCode::BAD_REQUEST,
            "too_many_decisions",
            "too many row decisions",
        );
    }
    for d in &input.decisions {
        let Some(action) = parse_duplicate_action(&d.action) else {
            return json_error(
                StatusCode::BAD_REQUEST,
                "invalid_action",
                "action must be skip, replace, merge or import_anyway",
            );
        };
        let res = sqlx::query(
            "UPDATE import_rows SET action=$1 WHERE id=$2 AND import_id=$3 AND status='pending' AND duplicate_kind IS NOT NULL",
        )
        .bind(action)
        .bind(d.row_id)
        .bind(id)
        .execute(&mut *tx)
        .await;
        match res {
            Ok(r) if r.rows_affected() == 1 => {}
            _ => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_row",
                    "decision references a row that is not a pending duplicate",
                )
            }
        }
    }
    if let Err(e) = sqlx::query(
        "UPDATE import_rows SET action = COALESCE(action, $2) WHERE import_id=$1 AND status='pending' AND duplicate_kind IS NOT NULL",
    )
    .bind(id)
    .bind(default_action)
    .execute(&mut *tx)
    .await
    {
        tracing::error!(error = %e, "import commit action update failed");
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        );
    }
    let _ = sqlx::query(
        "UPDATE import_rows SET action='import' WHERE import_id=$1 AND status='pending' AND duplicate_kind IS NULL",
    )
    .bind(id)
    .execute(&mut *tx)
    .await;
    if let Err(e) = sqlx::query(
        "UPDATE imports SET status='processing', default_duplicate_action=$2, last_error=NULL, updated_at=now() WHERE id=$1 AND owner_id=$3",
    )
    .bind(id)
    .bind(default_action)
    .bind(owner)
    .execute(&mut *tx)
    .await
    {
        tracing::error!(error = %e, "import commit status update failed");
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        );
    }
    let dedupe = format!("import:{id}");
    if let Err(e) = jobs::enqueue_tx(
        &mut tx,
        jobs::KIND_IMPORT,
        json!({"import_id": id}),
        owner,
        Some(&dedupe),
        4,
    )
    .await
    {
        tracing::error!(error = %e, "import job enqueue failed");
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        );
    }
    if let Err(e) = tx.commit().await {
        tracing::error!(error = %e, "import commit failed");
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        );
    }
    match load_import_summary(&state.pool, owner, id).await {
        Ok(Some(summary)) => (
            StatusCode::ACCEPTED,
            [(header::CACHE_CONTROL, "private, no-store")],
            Json(json!({"import": summary})),
        )
            .into_response(),
        _ => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        ),
    }
}

pub async fn h_import_cancel(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> Response {
    let owner = auth.effective_user_id;
    let mut tx = match state.pool.begin().await {
        Ok(t) => t,
        Err(e) => {
            tracing::error!(error = %e, "import cancel begin failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    };
    let status: Result<Option<String>, _> =
        sqlx::query_scalar("SELECT status FROM imports WHERE id=$1 AND owner_id=$2 FOR UPDATE")
            .bind(id)
            .bind(owner)
            .fetch_optional(&mut *tx)
            .await;
    match status {
        Ok(Some(s)) if s == "pending_review" => {}
        Ok(Some(s)) if s == "cancelled" => {
            let _ = tx.commit().await;
            return Json(json!({"ok": true})).into_response();
        }
        Ok(Some(_)) => {
            return json_error(
                StatusCode::CONFLICT,
                "invalid_state",
                "only imports awaiting review can be cancelled",
            )
        }
        Ok(None) => return json_error(StatusCode::NOT_FOUND, "not_found", "import not found"),
        Err(e) => {
            tracing::error!(error = %e, "import cancel lock failed");
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal server error",
            );
        }
    }
    if let Err(e) = sqlx::query("DELETE FROM import_rows WHERE import_id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await
    {
        tracing::error!(error = %e, "import cancel rows failed");
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        );
    }
    if let Err(e) = sqlx::query(
        "UPDATE imports SET status='cancelled', updated_at=now(), completed_at=now() WHERE id=$1 AND owner_id=$2",
    )
    .bind(id)
    .bind(owner)
    .execute(&mut *tx)
    .await
    {
        tracing::error!(error = %e, "import cancel failed");
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        );
    }
    if let Err(e) = tx.commit().await {
        tracing::error!(error = %e, "import cancel commit failed");
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal server error",
        );
    }
    (StatusCode::OK, Json(json!({"ok": true}))).into_response()
}

// ---------------- background import execution ----------------

fn stored_links(row: &StagedRow) -> Vec<StoredLink> {
    let parsed: Vec<StoredLink> =
        serde_json::from_value::<Vec<StoredLink>>(row.links.clone()).unwrap_or_default();
    if parsed.is_empty() && !row.url.trim().is_empty() {
        vec![StoredLink {
            url: row.url.clone(),
            label: None,
            icon: None,
            tags: Vec::new(),
            sort_order: 0,
        }]
    } else {
        let mut links = parsed;
        links.sort_by_key(|l| l.sort_order);
        let mut seen = std::collections::HashSet::new();
        links.retain(|l| seen.insert(l.url.clone()));
        links
    }
}

async fn ensure_tag_tx(
    tx: &mut Transaction<'_, Postgres>,
    owner: Uuid,
    name: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(None);
    }
    let id: Option<Uuid> = sqlx::query_scalar(
        r#"INSERT INTO tags (id, owner_id, name) VALUES (gen_random_uuid(), $1, $2)
           ON CONFLICT (owner_id, name) DO UPDATE SET name=excluded.name RETURNING id"#,
    )
    .bind(owner)
    .bind(name)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(id)
}

async fn enqueue_metadata_tx(
    tx: &mut Transaction<'_, Postgres>,
    owner: Uuid,
    item_id: Uuid,
    link_id: Uuid,
) -> Result<(), sqlx::Error> {
    let key = format!("metadata:{link_id}");
    jobs::enqueue_tx(
        tx,
        jobs::KIND_METADATA,
        json!({"item_id": item_id, "link_id": link_id}),
        owner,
        Some(&key),
        4,
    )
    .await
}

async fn insert_tags_tx(
    tx: &mut Transaction<'_, Postgres>,
    owner: Uuid,
    item_id: Uuid,
    tags: &[String],
) -> Result<(), sqlx::Error> {
    for tag in clean_tags(tags.iter().cloned()) {
        if let Some(tid) = ensure_tag_tx(tx, owner, &tag).await? {
            sqlx::query(
                "INSERT INTO item_tags (item_id, tag_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
            )
            .bind(item_id)
            .bind(tid)
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(())
}

async fn resolve_folder(
    pool: &PgPool,
    owner: Uuid,
    folder_path: &str,
    cache: &mut std::collections::HashMap<String, Uuid>,
) -> Result<Option<Uuid>, String> {
    let path = folder_path.trim();
    if path.is_empty() {
        return Ok(None);
    }
    if let Some(id) = cache.get(path) {
        return Ok(Some(*id));
    }
    match crate::folders::create_path(pool, owner, path, None, None, None).await {
        Ok(f) => {
            cache.insert(path.to_string(), f.id);
            Ok(Some(f.id))
        }
        Err(e) => Err(e.message),
    }
}

async fn resolve_target(
    pool: &PgPool,
    owner: Uuid,
    import_id: Uuid,
    row: &StagedRow,
) -> Option<Uuid> {
    if let Some(item_id) = row.duplicate_item_id {
        let ok: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM items WHERE id=$1 AND owner_id=$2")
                .bind(item_id)
                .bind(owner)
                .fetch_optional(pool)
                .await
                .ok()
                .flatten();
        if ok.is_some() {
            return ok;
        }
    }
    if let Some(row_id) = row.duplicate_row_id {
        let item_id: Option<Uuid> = sqlx::query_scalar(
            r#"SELECT r.item_id FROM import_rows r
               JOIN items i ON i.id = r.item_id
               WHERE r.id=$1 AND r.import_id=$2 AND i.owner_id=$3
                 AND r.status IN ('imported','replaced','merged')"#,
        )
        .bind(row_id)
        .bind(import_id)
        .bind(owner)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
        if item_id.is_some() {
            return item_id;
        }
    }
    None
}

async fn record_row_error(pool: &PgPool, row_id: Uuid, message: &str) {
    let safe: String = message.chars().take(300).collect();
    let _ = sqlx::query(
        "UPDATE import_rows SET status='error', error=$2, processed_at=now() WHERE id=$1 AND status='pending'",
    )
    .bind(row_id)
    .bind(safe)
    .execute(pool)
    .await;
}

async fn create_new_item_row(
    pool: &PgPool,
    owner: Uuid,
    import_id: Uuid,
    row: &StagedRow,
    folder_id: Option<Uuid>,
    home_id: Option<Uuid>,
) -> Result<Uuid, String> {
    let mut tx = pool.begin().await.map_err(|e| {
        tracing::error!(error = %e, "import row begin failed");
        "could not save this row".to_string()
    })?;
    let item_id = Uuid::new_v4();
    let folder = folder_id.or(home_id);
    let title = if row.title.trim().is_empty() {
        "Untitled".to_string()
    } else {
        row.title.clone()
    };
    let type_ = row.item_type.clone().unwrap_or_else(|| {
        if row.url.trim().is_empty() {
            "app".to_string()
        } else {
            crate::api::detect_type(&row.url)
        }
    });
    let icon = row.icon.clone().unwrap_or_else(|| {
        if row.url.trim().is_empty() {
            "globe".to_string()
        } else {
            crate::api::guess_icon(&row.url, &title)
        }
    });
    let color = row.color.clone().unwrap_or_else(|| "#0a0a0a".to_string());
    sqlx::query(
        r#"INSERT INTO items
           (id, owner_id, folder_id, title, description, icon, color, type,
            is_favorite, is_unread, is_archived, is_reading_list, created_at, updated_at)
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,
                   COALESCE($13::timestamptz, now()),
                   COALESCE($14::timestamptz, $13::timestamptz, now()))"#,
    )
    .bind(item_id)
    .bind(owner)
    .bind(folder)
    .bind(&title)
    .bind(&row.description)
    .bind(&icon)
    .bind(&color)
    .bind(&type_)
    .bind(row.is_favorite)
    .bind(row.is_unread)
    .bind(row.is_archived)
    .bind(row.is_reading_list)
    .bind(row.added_at)
    .bind(row.modified_at)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "import item insert failed");
        "could not save this row".to_string()
    })?;
    insert_tags_tx(&mut tx, owner, item_id, &row.tags)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "import tags insert failed");
            "could not save this row".to_string()
        })?;
    let links = stored_links(row);
    for (idx, link) in links.iter().enumerate() {
        let link_id = Uuid::new_v4();
        let tags = clean_tags(link.tags.iter().cloned());
        let tags_text = tags.join(" ");
        let res = sqlx::query(
            r#"INSERT INTO item_links (id, item_id, url, label, icon, tags, tags_text, sort_order)
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
               ON CONFLICT (item_id, url) DO NOTHING"#,
        )
        .bind(link_id)
        .bind(item_id)
        .bind(&link.url)
        .bind(&link.label)
        .bind(&link.icon)
        .bind(&tags)
        .bind(&tags_text)
        .bind(if link.sort_order != 0 {
            link.sort_order
        } else {
            idx as i32
        })
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "import link insert failed");
            "could not save this row".to_string()
        })?;
        if res.rows_affected() > 0 {
            let _ = enqueue_metadata_tx(&mut tx, owner, item_id, link_id).await;
        }
    }
    sqlx::query(
        "UPDATE import_rows SET status='imported', item_id=$2, error=NULL, processed_at=now() WHERE id=$1",
    )
    .bind(row.id)
    .bind(item_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "import row update failed");
        "could not save this row".to_string()
    })?;
    let _ = sqlx::query("UPDATE imports SET updated_at=now() WHERE id=$1")
        .bind(import_id)
        .execute(&mut *tx)
        .await;
    tx.commit().await.map_err(|e| {
        tracing::error!(error = %e, "import row commit failed");
        "could not save this row".to_string()
    })?;
    Ok(item_id)
}

#[derive(Debug, FromRow)]
struct ExistingItem {
    title: String,
    description: Option<String>,
    icon: String,
    color: String,
    type_: String,
    folder_id: Option<Uuid>,
    is_favorite: bool,
    is_archived: bool,
    is_reading_list: bool,
    created_at: OffsetDateTime,
}

async fn update_link_tx(
    tx: &mut Transaction<'_, Postgres>,
    item_id: Uuid,
    matched_link_id: Option<Uuid>,
    primary: bool,
    link: &StoredLink,
) -> Result<bool, sqlx::Error> {
    let tags = clean_tags(link.tags.iter().cloned());
    let tags_text = tags.join(" ");
    if primary {
        if let Some(link_id) = matched_link_id {
            let res = sqlx::query(
                r#"UPDATE item_links
                   SET url=$1,
                       label=COALESCE($2, label),
                       icon=COALESCE($3, icon),
                       tags=CASE WHEN $4::text[] = '{}' THEN tags ELSE $4 END,
                       tags_text=CASE WHEN $4::text[] = '{}' THEN tags_text ELSE $5 END,
                       updated_at=now()
                   WHERE id=$6 AND item_id=$7"#,
            )
            .bind(&link.url)
            .bind(&link.label)
            .bind(&link.icon)
            .bind(&tags)
            .bind(&tags_text)
            .bind(link_id)
            .bind(item_id)
            .execute(&mut **tx)
            .await?;
            return Ok(res.rows_affected() > 0);
        }
    }
    let link_id = Uuid::new_v4();
    let res = sqlx::query(
        r#"INSERT INTO item_links (id, item_id, url, label, icon, tags, tags_text, sort_order)
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
           ON CONFLICT (item_id, url) DO UPDATE SET
             label=COALESCE(excluded.label, item_links.label),
             icon=COALESCE(excluded.icon, item_links.icon),
             tags=excluded.tags,
             tags_text=excluded.tags_text,
             updated_at=now()"#,
    )
    .bind(link_id)
    .bind(item_id)
    .bind(&link.url)
    .bind(&link.label)
    .bind(&link.icon)
    .bind(&tags)
    .bind(&tags_text)
    .bind(link.sort_order)
    .execute(&mut **tx)
    .await?;
    Ok(res.rows_affected() > 0)
}

async fn apply_replace_row(
    pool: &PgPool,
    owner: Uuid,
    import_id: Uuid,
    target_id: Uuid,
    row: &StagedRow,
    folder_id: Option<Uuid>,
) -> Result<(), String> {
    let mut tx = pool.begin().await.map_err(|e| {
        tracing::error!(error = %e, "import replace begin failed");
        "could not save this row".to_string()
    })?;
    let existing = sqlx::query_as::<_, ExistingItem>(
        r#"SELECT title, description, icon, color, type AS type_, folder_id,
                  is_favorite, is_archived, is_reading_list, created_at
           FROM items WHERE id=$1 AND owner_id=$2 FOR UPDATE"#,
    )
    .bind(target_id)
    .bind(owner)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "import replace load failed");
        "could not save this row".to_string()
    })?;
    let Some(ex) = existing else {
        return Err("existing item no longer exists".into());
    };
    let title = if row.title.trim().is_empty() {
        ex.title
    } else {
        row.title.clone()
    };
    let icon = row.icon.clone().unwrap_or_else(|| {
        if row.url.trim().is_empty() {
            ex.icon.clone()
        } else {
            crate::api::guess_icon(&row.url, &title)
        }
    });
    let color = row.color.clone().unwrap_or(ex.color);
    let type_ = row.item_type.clone().unwrap_or_else(|| {
        if row.url.trim().is_empty() {
            ex.type_.clone()
        } else {
            crate::api::detect_type(&row.url)
        }
    });
    let folder = folder_id.or(ex.folder_id);
    sqlx::query(
        r#"UPDATE items SET title=$1, description=$2, icon=$3, color=$4, type=$5,
                  folder_id=$6, is_favorite=$7, is_unread=$8, is_archived=$9,
                  is_reading_list=$10, updated_at=now()
           WHERE id=$11 AND owner_id=$12"#,
    )
    .bind(&title)
    .bind(&row.description)
    .bind(&icon)
    .bind(&color)
    .bind(&type_)
    .bind(folder)
    .bind(row.is_favorite)
    .bind(row.is_unread)
    .bind(row.is_archived)
    .bind(row.is_reading_list)
    .bind(target_id)
    .bind(owner)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "import replace item failed");
        "could not save this row".to_string()
    })?;
    let _ = sqlx::query("DELETE FROM item_tags WHERE item_id=$1")
        .bind(target_id)
        .execute(&mut *tx)
        .await;
    insert_tags_tx(&mut tx, owner, target_id, &row.tags)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "import replace tags failed");
            "could not save this row".to_string()
        })?;
    let links = stored_links(row);
    for (idx, link) in links.iter().enumerate() {
        let primary = idx == 0;
        let matched = if primary { row.duplicate_link_id } else { None };
        let _ = update_link_tx(&mut tx, target_id, matched, primary, link)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "import replace link failed");
                "could not save this row".to_string()
            })?;
    }
    sqlx::query(
        "UPDATE import_rows SET status='replaced', item_id=$2, error=NULL, processed_at=now() WHERE id=$1",
    )
    .bind(row.id)
    .bind(target_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "import replace row update failed");
        "could not save this row".to_string()
    })?;
    let _ = &ex.created_at;
    let _ = sqlx::query("UPDATE imports SET updated_at=now() WHERE id=$1")
        .bind(import_id)
        .execute(&mut *tx)
        .await;
    tx.commit().await.map_err(|e| {
        tracing::error!(error = %e, "import replace commit failed");
        "could not save this row".to_string()
    })?;
    Ok(())
}

async fn apply_merge_row(
    pool: &PgPool,
    owner: Uuid,
    import_id: Uuid,
    target_id: Uuid,
    row: &StagedRow,
    folder_id: Option<Uuid>,
    home_id: Option<Uuid>,
) -> Result<(), String> {
    let mut tx = pool.begin().await.map_err(|e| {
        tracing::error!(error = %e, "import merge begin failed");
        "could not save this row".to_string()
    })?;
    let existing = sqlx::query_as::<_, ExistingItem>(
        r#"SELECT title, description, icon, color, type AS type_, folder_id,
                  is_favorite, is_archived, is_reading_list, created_at
           FROM items WHERE id=$1 AND owner_id=$2 FOR UPDATE"#,
    )
    .bind(target_id)
    .bind(owner)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "import merge load failed");
        "could not save this row".to_string()
    })?;
    let Some(ex) = existing else {
        return Err("existing item no longer exists".into());
    };
    let title = if ex.title.trim().is_empty() {
        row.title.clone()
    } else {
        ex.title.clone()
    };
    let description = match (&ex.description, &row.description) {
        (Some(a), Some(b)) if !a.trim().is_empty() && !b.trim().is_empty() => {
            if a.contains(b.as_str()) || b.contains(a.as_str()) {
                Some(a.clone())
            } else {
                Some(format!("{a}\n\n{b}"))
            }
        }
        (Some(a), _) if !a.trim().is_empty() => Some(a.clone()),
        (_, Some(b)) => Some(b.clone()),
        _ => None,
    };
    let folder = match (ex.folder_id, folder_id) {
        (cur, Some(new_id)) if cur != Some(new_id) => {
            if cur.is_none() || cur == home_id {
                Some(new_id)
            } else {
                cur
            }
        }
        (cur, _) => cur,
    };
    sqlx::query(
        r#"UPDATE items SET title=$1, description=$2, folder_id=$3,
                  is_favorite=$4, is_archived=$5, is_reading_list=$6, updated_at=now()
           WHERE id=$7 AND owner_id=$8"#,
    )
    .bind(&title)
    .bind(&description)
    .bind(folder)
    .bind(ex.is_favorite || row.is_favorite)
    .bind(ex.is_archived)
    .bind(ex.is_reading_list || row.is_reading_list)
    .bind(target_id)
    .bind(owner)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "import merge item failed");
        "could not save this row".to_string()
    })?;
    // Union item tags, never delete existing ones.
    let mut existing_tags: Vec<String> = sqlx::query_scalar(
        "SELECT t.name FROM tags t JOIN item_tags it ON it.tag_id=t.id WHERE it.item_id=$1",
    )
    .bind(target_id)
    .fetch_all(&mut *tx)
    .await
    .unwrap_or_default();
    for tag in clean_tags(row.tags.iter().cloned()) {
        if !existing_tags.iter().any(|t| t == &tag) {
            if let Some(tid) = ensure_tag_tx(&mut tx, owner, &tag).await.map_err(|e| {
                tracing::error!(error = %e, "import merge tag failed");
                "could not save this row".to_string()
            })? {
                let _ = sqlx::query(
                    "INSERT INTO item_tags (item_id, tag_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
                )
                .bind(target_id)
                .bind(tid)
                .execute(&mut *tx)
                .await;
            }
            existing_tags.push(tag);
        }
    }
    // Merge links: match by canonical URL; union link tags or add missing links.
    let links = stored_links(row);
    let existing_links: Vec<(Uuid, String, Vec<String>)> = sqlx::query_as(
        "SELECT id, url, tags FROM item_links WHERE item_id=$1 ORDER BY sort_order, created_at",
    )
    .bind(target_id)
    .fetch_all(&mut *tx)
    .await
    .unwrap_or_default();
    let mut keys: std::collections::HashMap<String, (Uuid, Vec<String>)> = existing_links
        .into_iter()
        .map(|(id, url, tags)| (dedupe_url_key(&url), (id, tags)))
        .collect();
    for (idx, link) in links.iter().enumerate() {
        let key = dedupe_url_key(&link.url);
        let incoming_tags = clean_tags(link.tags.iter().cloned());
        if let Some((link_id, old_tags)) = keys.get(&key) {
            if !incoming_tags.is_empty() {
                let mut merged = old_tags.clone();
                for t in &incoming_tags {
                    if !merged.iter().any(|x| x == t) {
                        merged.push(t.clone());
                    }
                }
                let tags_text = merged.join(" ");
                let _ = sqlx::query(
                    "UPDATE item_links SET tags=$1, tags_text=$2, updated_at=now() WHERE id=$3 AND item_id=$4",
                )
                .bind(&merged)
                .bind(&tags_text)
                .bind(link_id)
                .bind(target_id)
                .execute(&mut *tx)
                .await;
            }
            continue;
        }
        let link_id = Uuid::new_v4();
        let tags_text = incoming_tags.join(" ");
        let res = sqlx::query(
            r#"INSERT INTO item_links (id, item_id, url, label, icon, tags, tags_text, sort_order)
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
               ON CONFLICT (item_id, url) DO NOTHING"#,
        )
        .bind(link_id)
        .bind(target_id)
        .bind(&link.url)
        .bind(&link.label)
        .bind(&link.icon)
        .bind(&incoming_tags)
        .bind(&tags_text)
        .bind(if link.sort_order != 0 {
            link.sort_order
        } else {
            idx as i32
        })
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "import merge link failed");
            "could not save this row".to_string()
        })?;
        if res.rows_affected() > 0 {
            keys.insert(key, (link_id, incoming_tags));
            let _ = enqueue_metadata_tx(&mut tx, owner, target_id, link_id).await;
        }
    }
    sqlx::query(
        "UPDATE import_rows SET status='merged', item_id=$2, error=NULL, processed_at=now() WHERE id=$1",
    )
    .bind(row.id)
    .bind(target_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "import merge row update failed");
        "could not save this row".to_string()
    })?;
    let _ = ex.created_at;
    let _ = sqlx::query("UPDATE imports SET updated_at=now() WHERE id=$1")
        .bind(import_id)
        .execute(&mut *tx)
        .await;
    tx.commit().await.map_err(|e| {
        tracing::error!(error = %e, "import merge commit failed");
        "could not save this row".to_string()
    })?;
    Ok(())
}

pub async fn execute_import_job(state: &AppState, import_id: Uuid) -> Result<(), String> {
    let row: Option<(Uuid, String)> =
        sqlx::query_as("SELECT owner_id, status FROM imports WHERE id=$1")
            .bind(import_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "import job load failed");
                "import load failed".to_string()
            })?;
    let Some((owner, status)) = row else {
        return Ok(());
    };
    if status != "processing" {
        return Ok(());
    }
    let rows = sqlx::query_as::<_, StagedRow>(
        r#"SELECT id, row_number, title, url, raw_url, description, folder_path, icon, color, item_type, tags, links, added_at, modified_at, is_unread, is_archived, is_favorite, is_reading_list, duplicate_kind, duplicate_item_id, duplicate_link_id, duplicate_row_id, duplicate_title, action, status, item_id, error, processed_at
           FROM import_rows WHERE import_id=$1 AND status='pending' ORDER BY row_number"#,
    )
    .bind(import_id)
    .fetch_all(&state.pool)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "import job rows failed");
        "import rows load failed".to_string()
    })?;
    let home_id = crate::auth::default_folder_id(&state.pool, owner).await;
    let mut folder_cache: std::collections::HashMap<String, Uuid> =
        std::collections::HashMap::new();

    for row in rows {
        let action = row.action.as_deref().unwrap_or("import");
        if row.duplicate_kind.is_some() && action == "skip" {
            let _ = sqlx::query(
                "UPDATE import_rows SET status='skipped', processed_at=now() WHERE id=$1 AND status='pending'",
            )
            .bind(row.id)
            .execute(&state.pool)
            .await;
            continue;
        }
        let want_replace = row.duplicate_kind.is_some() && action == "replace";
        let want_merge = row.duplicate_kind.is_some() && action == "merge";
        let folder_id =
            match resolve_folder(&state.pool, owner, &row.folder_path, &mut folder_cache).await {
                Ok(id) => id,
                Err(msg) => {
                    record_row_error(&state.pool, row.id, &msg).await;
                    continue;
                }
            };
        let target = if want_replace || want_merge {
            resolve_target(&state.pool, owner, import_id, &row).await
        } else {
            None
        };
        let result = if let Some(target_id) = target {
            if want_replace {
                apply_replace_row(&state.pool, owner, import_id, target_id, &row, folder_id).await
            } else {
                apply_merge_row(
                    &state.pool,
                    owner,
                    import_id,
                    target_id,
                    &row,
                    folder_id,
                    home_id,
                )
                .await
            }
        } else {
            create_new_item_row(&state.pool, owner, import_id, &row, folder_id, home_id)
                .await
                .map(|_| ())
        };
        if let Err(msg) = result {
            record_row_error(&state.pool, row.id, &msg).await;
            state
                .metrics
                .inc("import_rows_total", &[("result", "error")]);
        } else {
            state
                .metrics
                .inc("import_rows_total", &[("result", "imported")]);
        }
    }

    let counts: (i64, i64, i64, i64, i64) = sqlx::query_as(
        r#"SELECT
             count(*) FILTER (WHERE status='imported')::bigint,
             count(*) FILTER (WHERE status='skipped')::bigint,
             count(*) FILTER (WHERE status='replaced')::bigint,
             count(*) FILTER (WHERE status='merged')::bigint,
             count(*) FILTER (WHERE status='error')::bigint
           FROM import_rows WHERE import_id=$1"#,
    )
    .bind(import_id)
    .fetch_one(&state.pool)
    .await
    .unwrap_or((0, 0, 0, 0, 0));
    let _ = sqlx::query(
        "UPDATE imports SET status='completed', completed_at=now(), updated_at=now(), last_error=NULL WHERE id=$1 AND status='processing'",
    )
    .bind(import_id)
    .execute(&state.pool)
    .await;
    state.metrics.inc(
        "imports_total",
        &[
            ("format", "commit"),
            (
                "result",
                if counts.4 > 0 && counts.0 + counts.2 + counts.3 == 0 {
                    "errors"
                } else {
                    "completed"
                },
            ),
        ],
    );
    Ok(())
}

pub async fn mark_import_job_failed(pool: &PgPool, payload: &serde_json::Value) {
    let Some(import_id) = payload
        .get("import_id")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<Uuid>().ok())
    else {
        return;
    };
    let _ = sqlx::query(
        "UPDATE imports SET status='failed', last_error='import processing failed', completed_at=now(), updated_at=now() WHERE id=$1 AND status='processing'",
    )
    .bind(import_id)
    .execute(pool)
    .await;
}

// ---------------- background metadata fetch ----------------

fn host_title(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_string())
        })
        .unwrap_or_default()
}

fn title_needs_fill(current: &str, url: &str) -> bool {
    let t = current.trim();
    if t.is_empty() || t == url.trim() {
        return true;
    }
    let host = host_title(url);
    !host.is_empty() && t.eq_ignore_ascii_case(&host)
}

fn metadata_retryable(reason: &str) -> bool {
    matches!(
        reason,
        "dns"
            | "fetch"
            | "read"
            | "status"
            | "redirect"
            | "redirect target"
            | "client"
            | "too many redirects"
    )
}

pub async fn execute_metadata_job(
    state: &AppState,
    owner_id: Uuid,
    item_id: Uuid,
    link_id: Uuid,
) -> Result<(), String> {
    let link: Option<(String, String, Option<String>)> = sqlx::query_as(
        r#"SELECT l.url, i.title, i.description
           FROM item_links l JOIN items i ON i.id = l.item_id
           WHERE l.id=$1 AND l.item_id=$2 AND i.owner_id=$3"#,
    )
    .bind(link_id)
    .bind(item_id)
    .bind(owner_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "metadata job load failed");
        "metadata load failed".to_string()
    })?;
    let Some((url, title, description)) = link else {
        return Ok(());
    };
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Ok(());
    }
    match crate::preview::fetch_metadata(&url, state.config.preview_allow_private).await {
        Ok(meta) => {
            let mut tx = state.pool.begin().await.map_err(|e| {
                tracing::error!(error = %e, "metadata transaction begin failed");
                "metadata save failed".to_string()
            })?;
            if let Some(new_title) = meta.title.as_deref() {
                if title_needs_fill(&title, &url) && !new_title.trim().is_empty() {
                    let _ = sqlx::query("UPDATE items SET title=$1 WHERE id=$2 AND owner_id=$3")
                        .bind(new_title)
                        .bind(item_id)
                        .bind(owner_id)
                        .execute(&mut *tx)
                        .await;
                }
            }
            if description
                .as_deref()
                .map(|d| d.trim().is_empty())
                .unwrap_or(true)
            {
                if let Some(desc) = meta.description.as_deref() {
                    let _ =
                        sqlx::query("UPDATE items SET description=$1 WHERE id=$2 AND owner_id=$3")
                            .bind(desc)
                            .bind(item_id)
                            .bind(owner_id)
                            .execute(&mut *tx)
                            .await;
                }
            }
            let (status, image_url, content_type, image) = match &meta.preview {
                Some(p) => (
                    "ok",
                    Some(p.image_url.clone()),
                    Some(p.content_type.clone()),
                    Some(p.bytes.clone()),
                ),
                None => ("none", None, None, None),
            };
            let (favicon, favicon_type) = match &meta.favicon {
                Some(f) => (Some(f.bytes.clone()), Some(f.content_type.clone())),
                None => (None, None),
            };
            let _ = sqlx::query(
                r#"INSERT INTO link_previews
                   (link_id, status, image_url, content_type, image, favicon,
                    favicon_content_type, site_name, description, fetched_at)
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,now())
                   ON CONFLICT (link_id) DO UPDATE SET
                     status = CASE
                       WHEN link_previews.status='ok' AND excluded.image IS NULL THEN 'ok'
                       ELSE excluded.status END,
                     image_url = COALESCE(excluded.image_url, link_previews.image_url),
                     content_type = COALESCE(excluded.content_type, link_previews.content_type),
                     image = COALESCE(excluded.image, link_previews.image),
                     favicon = COALESCE(excluded.favicon, link_previews.favicon),
                     favicon_content_type = COALESCE(excluded.favicon_content_type, link_previews.favicon_content_type),
                     site_name = COALESCE(excluded.site_name, link_previews.site_name),
                     description = COALESCE(excluded.description, link_previews.description),
                     fetched_at = now()"#,
            )
            .bind(link_id)
            .bind(status)
            .bind(&image_url)
            .bind(&content_type)
            .bind(&image)
            .bind(&favicon)
            .bind(&favicon_type)
            .bind(&meta.site_name)
            .bind(&meta.description)
            .execute(&mut *tx)
            .await;
            tx.commit().await.map_err(|e| {
                tracing::error!(error = %e, "metadata transaction commit failed");
                "metadata save failed".to_string()
            })?;
            state.metrics.inc("previews_total", &[("result", "ok")]);
            Ok(())
        }
        Err(reason) => {
            state.metrics.inc("previews_total", &[("result", reason)]);
            if metadata_retryable(reason) {
                Err(reason.to_string())
            } else {
                Ok(())
            }
        }
    }
}

pub async fn h_link_favicon(
    Path((id, link_id)): Path<(Uuid, Uuid)>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> Response {
    let row: Option<(Vec<u8>, Option<String>)> = sqlx::query_as(
        r#"SELECT p.favicon, p.favicon_content_type FROM link_previews p
           JOIN item_links l ON l.id=p.link_id
           JOIN items i ON i.id=l.item_id
           WHERE p.link_id=$1 AND l.item_id=$2 AND i.owner_id=$3
             AND p.favicon IS NOT NULL"#,
    )
    .bind(link_id)
    .bind(id)
    .bind(auth.effective_user_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    match row {
        Some((bytes, ctype)) => {
            let ct = ctype.unwrap_or_else(|| "image/x-icon".to_string());
            let mut resp = (StatusCode::OK, bytes).into_response();
            if let Ok(v) = HeaderValue::from_str(&ct) {
                resp.headers_mut().insert("Content-Type", v);
            }
            resp.headers_mut().insert(
                "Cache-Control",
                HeaderValue::from_static("private, max-age=86400"),
            );
            resp.headers_mut().insert(
                "X-Content-Type-Options",
                HeaderValue::from_static("nosniff"),
            );
            resp
        }
        None => json_error(StatusCode::NOT_FOUND, "no_favicon", "no favicon"),
    }
}

// Small helper used in tests and kept private to the module.
#[allow(dead_code)]
fn format_label(f: ImportFormat) -> &'static str {
    f.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_action_parsing_is_strict() {
        assert_eq!(parse_duplicate_action("skip"), Some("skip"));
        assert_eq!(parse_duplicate_action(" Replace "), Some("replace"));
        assert_eq!(parse_duplicate_action("merge"), Some("merge"));
        assert_eq!(
            parse_duplicate_action("import_anyway"),
            Some("import_anyway")
        );
        assert_eq!(parse_duplicate_action("delete"), None);
        assert_eq!(parse_duplicate_action(""), None);
    }

    #[test]
    fn filename_is_reduced_to_basename_and_sanitized() {
        assert_eq!(
            sanitize_filename(Some("/tmp/evil/../bookmarks.html".into())),
            Some("bookmarks.html".into())
        );
        assert_eq!(
            sanitize_filename(Some("C:\\Users\\a\\export.csv".into())),
            Some("export.csv".into())
        );
        assert_eq!(
            sanitize_filename(Some("bad\nname".into())),
            Some("badname".into())
        );
        assert_eq!(sanitize_filename(Some("   ".into())), None);
    }

    #[test]
    fn metadata_title_placeholder_detection() {
        assert!(title_needs_fill("", "https://example.com/a"));
        assert!(title_needs_fill("example.com", "https://www.example.com/a"));
        assert!(title_needs_fill(
            "https://example.com/a",
            "https://example.com/a"
        ));
        assert!(!title_needs_fill("Real Title", "https://example.com/a"));
        assert!(metadata_retryable("dns"));
        assert!(metadata_retryable("fetch"));
        assert!(!metadata_retryable("blocked address"));
        assert!(!metadata_retryable("not html"));
    }
}
