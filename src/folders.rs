use axum::http::StatusCode;
use serde::Serialize;
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

pub const MAX_DEPTH: i64 = 8;
pub const MAX_NAME_LEN: usize = 100;
pub const MAX_PATH_SEGMENTS: usize = 8;

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct FolderRow {
    pub id: Uuid,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub sort_order: i32,
    pub is_default: bool,
    pub parent_id: Option<Uuid>,
    pub is_pinned: bool,
}

#[derive(Debug, Clone)]
pub struct FolderError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl FolderError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
    pub fn invalid_name(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_name", message)
    }
    pub fn depth_exceeded() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "depth_exceeded",
            format!("folder nesting is limited to {MAX_DEPTH} levels"),
        )
    }
    pub fn cycle() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "cycle",
            "a folder cannot be moved into itself or its descendant",
        )
    }
    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "folder not found")
    }
    pub fn duplicate() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "duplicate_name",
            "a folder with this name already exists here",
        )
    }
    pub fn not_empty() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "folder_not_empty",
            "folder contains items or child folders",
        )
    }
}

impl FolderError {
    pub fn into_response(self) -> axum::response::Response {
        use axum::response::IntoResponse;
        (
            self.status,
            axum::Json(serde_json::json!({
                "error": self.code,
                "error_description": self.message,
            })),
        )
            .into_response()
    }
}

pub fn validate_segment(raw: &str) -> Result<String, FolderError> {
    let name = raw.trim().to_string();
    if name.is_empty() {
        return Err(FolderError::invalid_name("folder name is required"));
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(FolderError::invalid_name(format!(
            "folder names are limited to {MAX_NAME_LEN} characters"
        )));
    }
    if name.contains('/') || name.chars().any(|c| c.is_control()) {
        return Err(FolderError::invalid_name("invalid folder name"));
    }
    Ok(name)
}

/// Parse a path like `xyc/fsh/shgjh` into validated segments.
pub fn parse_path(raw: &str) -> Result<Vec<String>, FolderError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FolderError::invalid_name("folder name is required"));
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() > MAX_PATH_SEGMENTS {
        return Err(FolderError::depth_exceeded());
    }
    let mut out = Vec::with_capacity(parts.len());
    for p in parts {
        out.push(validate_segment(p)?);
    }
    Ok(out)
}

async fn lock_owner(tx: &mut Transaction<'_, Postgres>, owner: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(owner.to_string())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn folder_depth(
    tx: &mut Transaction<'_, Postgres>,
    owner: Uuid,
    id: Uuid,
) -> Result<Option<i64>, sqlx::Error> {
    let depth: Option<i64> = sqlx::query_scalar(
        r#"
        WITH RECURSIVE chain AS (
            SELECT id, parent_id, 1::bigint AS depth
            FROM folders WHERE id=$1 AND owner_id=$2
            UNION ALL
            SELECT f.id, f.parent_id, c.depth + 1
            FROM folders f JOIN chain c ON f.id = c.parent_id
            WHERE f.owner_id=$2
        )
        SELECT max(depth) FROM chain
        "#,
    )
    .bind(id)
    .bind(owner)
    .fetch_one(&mut **tx)
    .await?;
    Ok(depth)
}

async fn is_descendant(
    tx: &mut Transaction<'_, Postgres>,
    owner: Uuid,
    ancestor: Uuid,
    candidate: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        WITH RECURSIVE anc AS (
            SELECT id, parent_id FROM folders WHERE id=$1 AND owner_id=$2
            UNION ALL
            SELECT f.id, f.parent_id FROM folders f JOIN anc a ON f.id = a.parent_id
            WHERE f.owner_id=$2
        )
        SELECT EXISTS(SELECT 1 FROM anc WHERE id=$3)
        "#,
    )
    .bind(candidate)
    .bind(owner)
    .bind(ancestor)
    .fetch_one(&mut **tx)
    .await
}

/// Maximum relative depth inside a subtree (a single folder is 1).
async fn subtree_height(
    tx: &mut Transaction<'_, Postgres>,
    owner: Uuid,
    id: Uuid,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        WITH RECURSIVE sub AS (
            SELECT id, 1::bigint AS depth FROM folders WHERE id=$1 AND owner_id=$2
            UNION ALL
            SELECT f.id, s.depth + 1 FROM folders f JOIN sub s ON f.parent_id = s.id
            WHERE f.owner_id=$2
        )
        SELECT COALESCE(max(depth), 0) FROM sub
        "#,
    )
    .bind(id)
    .bind(owner)
    .fetch_one(&mut **tx)
    .await
}

async fn next_sort_order(
    tx: &mut Transaction<'_, Postgres>,
    owner: Uuid,
    parent_id: Option<Uuid>,
) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COALESCE(max(sort_order), -1) + 1 FROM folders WHERE owner_id=$1 AND parent_id IS NOT DISTINCT FROM $2",
    )
    .bind(owner)
    .bind(parent_id)
    .fetch_one(&mut **tx)
    .await
}

async fn fetch_row(
    tx: &mut Transaction<'_, Postgres>,
    owner: Uuid,
    id: Uuid,
) -> Result<Option<FolderRow>, sqlx::Error> {
    sqlx::query_as::<_, FolderRow>(
        "SELECT id,name,color,icon,sort_order,is_default,parent_id,is_pinned FROM folders WHERE id=$1 AND owner_id=$2",
    )
    .bind(id)
    .bind(owner)
    .fetch_optional(&mut **tx)
    .await
}

pub async fn ensure_home_folder(pool: &PgPool, owner: Uuid) -> Option<Uuid> {
    if let Ok(Some(id)) = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM folders WHERE owner_id=$1 AND is_default=true ORDER BY sort_order LIMIT 1",
    )
    .bind(owner)
    .fetch_optional(pool)
    .await
    {
        return Some(id);
    }
    let _ = sqlx::query(
        "INSERT INTO folders (id, owner_id, name, is_default, sort_order) VALUES (gen_random_uuid(),$1,'Home',true,0) ON CONFLICT DO NOTHING",
    )
    .bind(owner)
    .execute(pool)
    .await;
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM folders WHERE owner_id=$1 AND is_default=true ORDER BY sort_order LIMIT 1",
    )
    .bind(owner)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

pub async fn list_folders(pool: &PgPool, owner: Uuid) -> Vec<FolderRow> {
    let _ = ensure_home_folder(pool, owner).await;
    sqlx::query_as::<_, FolderRow>(
        "SELECT id,name,color,icon,sort_order,is_default,parent_id,is_pinned FROM folders WHERE owner_id=$1 ORDER BY is_pinned DESC, sort_order, name",
    )
    .bind(owner)
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

/// Create a folder (or a path of nested folders). Missing ancestors are created
/// top-down in one transaction; existing segments are reused.
pub async fn create_path(
    pool: &PgPool,
    owner: Uuid,
    raw: &str,
    parent_id: Option<Uuid>,
    color: Option<&str>,
    icon: Option<&str>,
) -> Result<FolderRow, FolderError> {
    let segments = parse_path(raw)?;
    let mut tx = pool.begin().await.map_err(|_| {
        FolderError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "database error",
        )
    })?;
    lock_owner(&mut tx, owner).await.map_err(db_err)?;

    let mut current_parent = parent_id;
    let base_depth = match parent_id {
        Some(pid) => {
            let d = folder_depth(&mut tx, owner, pid).await.map_err(db_err)?;
            let depth = d.ok_or_else(FolderError::not_found)?;
            current_parent = Some(pid);
            depth
        }
        None => 0,
    };
    if base_depth + segments.len() as i64 > MAX_DEPTH {
        return Err(FolderError::depth_exceeded());
    }

    let last_idx = segments.len() - 1;
    let mut leaf_id = Uuid::nil();
    for (idx, seg) in segments.iter().enumerate() {
        let existing: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM folders WHERE owner_id=$1 AND parent_id IS NOT DISTINCT FROM $2 AND name=$3",
        )
        .bind(owner)
        .bind(current_parent)
        .bind(seg)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let id = if let Some(id) = existing {
            if idx == last_idx && (color.is_some() || icon.is_some()) {
                let _ = sqlx::query(
                    "UPDATE folders SET color=COALESCE($1::text, color), icon=COALESCE($2::text, icon), updated_at=now() WHERE id=$3 AND owner_id=$4",
                )
                .bind(color)
                .bind(icon)
                .bind(id)
                .bind(owner)
                .execute(&mut *tx)
                .await;
            }
            id
        } else {
            let is_leaf = idx == last_idx;
            let sort = next_sort_order(&mut tx, owner, current_parent)
                .await
                .map_err(db_err)?;
            let new_id = Uuid::new_v4();
            let res = sqlx::query(
                "INSERT INTO folders (id, owner_id, parent_id, name, color, icon, sort_order) VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING",
            )
            .bind(new_id)
            .bind(owner)
            .bind(current_parent)
            .bind(seg)
            .bind(if is_leaf { color } else { None })
            .bind(if is_leaf { icon } else { None })
            .bind(sort)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            if res.rows_affected() == 0 {
                sqlx::query_scalar(
                    "SELECT id FROM folders WHERE owner_id=$1 AND parent_id IS NOT DISTINCT FROM $2 AND name=$3",
                )
                .bind(owner)
                .bind(current_parent)
                .bind(seg)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_err)?
            } else {
                new_id
            }
        };
        leaf_id = id;
        current_parent = Some(id);
    }

    let row = fetch_row(&mut tx, owner, leaf_id)
        .await
        .map_err(db_err)?
        .ok_or_else(FolderError::not_found)?;
    tx.commit().await.map_err(db_err)?;
    Ok(row)
}

pub async fn ensure_folder(pool: &PgPool, owner: Uuid, raw: &str) -> Option<Uuid> {
    create_path(pool, owner, raw, None, None, None)
        .await
        .ok()
        .map(|f| f.id)
}

fn db_err(e: sqlx::Error) -> FolderError {
    if let sqlx::Error::Database(db) = &e {
        if db.code().as_deref() == Some("23505") {
            return FolderError::duplicate();
        }
    }
    tracing::error!(error = %e, "folder operation failed");
    FolderError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal",
        "internal server error",
    )
}

pub async fn update_folder(
    pool: &PgPool,
    owner: Uuid,
    id: Uuid,
    input: &crate::models::UpdateFolderInput,
) -> Result<FolderRow, FolderError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    lock_owner(&mut tx, owner).await.map_err(db_err)?;
    let cur = fetch_row(&mut tx, owner, id)
        .await
        .map_err(db_err)?
        .ok_or_else(FolderError::not_found)?;

    let new_name = match &input.name {
        Some(raw) => validate_segment(raw)?,
        None => cur.name.clone(),
    };

    let mut new_parent = cur.parent_id;
    let mut sort_order = cur.sort_order;
    if let Some(requested) = input.parent_id {
        if requested != cur.parent_id {
            if cur.is_default {
                return Err(FolderError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_move",
                    "the Home folder must stay at the top level",
                ));
            }
            if let Some(pid) = requested {
                if pid == id {
                    return Err(FolderError::cycle());
                }
                let parent_depth = folder_depth(&mut tx, owner, pid)
                    .await
                    .map_err(db_err)?
                    .ok_or_else(FolderError::not_found)?;
                if is_descendant(&mut tx, owner, id, pid)
                    .await
                    .map_err(db_err)?
                {
                    return Err(FolderError::cycle());
                }
                let height = subtree_height(&mut tx, owner, id).await.map_err(db_err)?;
                if parent_depth + height > MAX_DEPTH {
                    return Err(FolderError::depth_exceeded());
                }
            }
            new_parent = requested;
            sort_order = next_sort_order(&mut tx, owner, new_parent)
                .await
                .map_err(db_err)?;
        }
    }

    if new_name != cur.name || new_parent != cur.parent_id {
        let conflict: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM folders WHERE owner_id=$1 AND parent_id IS NOT DISTINCT FROM $2 AND name=$3 AND id<>$4",
        )
        .bind(owner)
        .bind(new_parent)
        .bind(&new_name)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        if conflict.is_some() {
            return Err(FolderError::duplicate());
        }
    }

    let new_color = input.color.clone().or_else(|| cur.color.clone());
    let new_icon = input.icon.clone().or_else(|| cur.icon.clone());
    let new_pinned = input.is_pinned.unwrap_or(cur.is_pinned);

    sqlx::query(
        "UPDATE folders SET name=$1, color=$2, icon=$3, parent_id=$4, sort_order=$5, is_pinned=$6, updated_at=now() WHERE id=$7 AND owner_id=$8",
    )
    .bind(&new_name)
    .bind(&new_color)
    .bind(&new_icon)
    .bind(new_parent)
    .bind(sort_order)
    .bind(new_pinned)
    .bind(id)
    .bind(owner)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;

    let row = fetch_row(&mut tx, owner, id)
        .await
        .map_err(db_err)?
        .ok_or_else(FolderError::not_found)?;
    tx.commit().await.map_err(db_err)?;
    Ok(row)
}

pub async fn reorder_folders(
    pool: &PgPool,
    owner: Uuid,
    parent_id: Option<Uuid>,
    ids: &[Uuid],
) -> Result<Vec<FolderRow>, FolderError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    lock_owner(&mut tx, owner).await.map_err(db_err)?;
    if let Some(pid) = parent_id {
        if folder_depth(&mut tx, owner, pid)
            .await
            .map_err(db_err)?
            .is_none()
        {
            return Err(FolderError::not_found());
        }
    }
    let siblings: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM folders WHERE owner_id=$1 AND parent_id IS NOT DISTINCT FROM $2 ORDER BY sort_order, name, id",
    )
    .bind(owner)
    .bind(parent_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut want: Vec<Uuid> = ids.to_vec();
    want.sort();
    want.dedup();
    let mut have = siblings.clone();
    have.sort();
    if want.len() != ids.len() || want != have {
        return Err(FolderError::new(
            StatusCode::BAD_REQUEST,
            "invalid_order",
            "order must list every sibling folder exactly once",
        ));
    }
    sqlx::query(
        "UPDATE folders f SET sort_order = (u.ord - 1)::int, updated_at=now() FROM unnest($2::uuid[]) WITH ORDINALITY AS u(id, ord) WHERE f.owner_id=$1 AND f.id=u.id",
    )
    .bind(owner)
    .bind(ids)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    let rows = sqlx::query_as::<_, FolderRow>(
        "SELECT id,name,color,icon,sort_order,is_default,parent_id,is_pinned FROM folders WHERE owner_id=$1 ORDER BY is_pinned DESC, sort_order, name",
    )
    .bind(owner)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(rows)
}

pub async fn delete_folder(pool: &PgPool, owner: Uuid, id: Uuid) -> Result<(), FolderError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    lock_owner(&mut tx, owner).await.map_err(db_err)?;
    let row = fetch_row(&mut tx, owner, id)
        .await
        .map_err(db_err)?
        .ok_or_else(FolderError::not_found)?;
    if row.is_default {
        return Err(FolderError::new(
            StatusCode::BAD_REQUEST,
            "cannot_delete_default",
            "cannot delete default folder",
        ));
    }
    let children: i64 =
        sqlx::query_scalar("SELECT count(*) FROM folders WHERE owner_id=$1 AND parent_id=$2")
            .bind(owner)
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
    let items: i64 =
        sqlx::query_scalar("SELECT count(*) FROM items WHERE owner_id=$1 AND folder_id=$2")
            .bind(owner)
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
    if children > 0 || items > 0 {
        return Err(FolderError::not_empty());
    }
    sqlx::query("DELETE FROM folders WHERE id=$1 AND owner_id=$2")
        .bind(id)
        .bind(owner)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

pub async fn move_items(
    pool: &PgPool,
    owner: Uuid,
    item_ids: &[Uuid],
    folder_id: Option<Uuid>,
) -> Result<u64, FolderError> {
    let target = match folder_id {
        Some(fid) => {
            let exists: Option<Uuid> =
                sqlx::query_scalar("SELECT id FROM folders WHERE id=$1 AND owner_id=$2")
                    .bind(fid)
                    .bind(owner)
                    .fetch_optional(pool)
                    .await
                    .map_err(db_err)?;
            exists.ok_or_else(FolderError::not_found)?
        }
        None => ensure_home_folder(pool, owner)
            .await
            .ok_or_else(FolderError::not_found)?,
    };
    if item_ids.is_empty() {
        return Ok(0);
    }
    let res = sqlx::query(
        "UPDATE items SET folder_id=$1, updated_at=now() WHERE owner_id=$2 AND id = ANY($3)",
    )
    .bind(target)
    .bind(owner)
    .bind(item_ids)
    .execute(pool)
    .await
    .map_err(db_err)?;
    Ok(res.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_parsing() {
        assert_eq!(parse_path("a/b/c").unwrap(), vec!["a", "b", "c"]);
        assert_eq!(parse_path("  a / b ").unwrap(), vec!["a", "b"]);
        assert_eq!(parse_path("single").unwrap(), vec!["single"]);
        assert_eq!(parse_path("").unwrap_err().code, "invalid_name");
        assert_eq!(parse_path("a//b").unwrap_err().code, "invalid_name");
        assert_eq!(parse_path("a/").unwrap_err().code, "invalid_name");
        assert_eq!(parse_path("/a").unwrap_err().code, "invalid_name");
        assert_eq!(
            parse_path("1/2/3/4/5/6/7/8/9").unwrap_err().code,
            "depth_exceeded"
        );
        let long = "x".repeat(MAX_NAME_LEN + 1);
        assert_eq!(parse_path(&long).unwrap_err().code, "invalid_name");
    }

    #[test]
    fn segment_validation() {
        assert_eq!(validate_segment("  Folder  ").unwrap(), "Folder");
        assert_eq!(validate_segment("Foo").unwrap(), "Foo");
        assert!(validate_segment("foo/bar").is_err());
        assert!(validate_segment("   ").is_err());
        assert!(validate_segment("bad\nname").is_err());
    }
}
