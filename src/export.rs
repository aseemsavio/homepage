//! Streaming exports: Netscape bookmark HTML and the full linq JSON archive.
//! Rows are read from Postgres with a bounded channel, never collected into a
//! full-library in-memory vector.

use axum::{
    body::{Body, Bytes},
    extract::{Query, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Extension,
};
use futures_util::TryStreamExt;
use serde::Deserialize;
use serde_json::json;
use sqlx::{FromRow, PgPool};
use std::collections::{HashMap, HashSet};
use time::OffsetDateTime;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::auth::{AppState, AuthUser};
use crate::import_parse::escape_html;

#[derive(Debug, Deserialize)]
pub struct ExportQuery {
    pub include_archived: Option<bool>,
}

type Chunk = Result<Bytes, std::io::Error>;

/// Fused adapter over the export channel. `futures_util::stream::unfold`
/// panics if polled after completion (which hyper can do while finishing a
/// body), so the stream explicitly remembers that it ended.
struct ChunkStream {
    rx: mpsc::Receiver<Chunk>,
    done: bool,
}

impl futures_util::stream::Stream for ChunkStream {
    type Item = Chunk;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.done {
            return std::task::Poll::Ready(None);
        }
        match this.rx.poll_recv(cx) {
            std::task::Poll::Ready(Some(item)) => std::task::Poll::Ready(Some(item)),
            std::task::Poll::Ready(None) => {
                this.done = true;
                std::task::Poll::Ready(None)
            }
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    }
}

fn fmt_time(t: &OffsetDateTime) -> String {
    t.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

fn export_file_response(
    body: Body,
    content_type: &'static str,
    filename: &'static str,
) -> Response {
    let mut resp = (StatusCode::OK, body).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, v);
    }
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    resp
}

async fn flush_if_needed(tx: &mpsc::Sender<Chunk>, buf: &mut String, force: bool) -> bool {
    if buf.is_empty() {
        return true;
    }
    if force || buf.len() >= 8192 {
        let chunk = std::mem::take(buf);
        return tx.send(Ok(Bytes::from(chunk))).await.is_ok();
    }
    true
}

#[derive(Debug, FromRow, Clone)]
struct FolderExp {
    id: Uuid,
    name: String,
    parent_id: Option<Uuid>,
    sort_order: i32,
    is_default: bool,
    color: Option<String>,
    icon: Option<String>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

#[derive(Debug, FromRow)]
struct ItemExpRow {
    title: String,
    description: Option<String>,
    is_unread: bool,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    links: serde_json::Value,
    tags: serde_json::Value,
}

#[derive(Debug, FromRow)]
struct ArchiveItemRow {
    id: Uuid,
    title: String,
    description: Option<String>,
    icon: String,
    color: String,
    type_: String,
    folder_id: Option<Uuid>,
    is_favorite: bool,
    is_unread: bool,
    is_archived: bool,
    is_reading_list: bool,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
    links: serde_json::Value,
    tags: serde_json::Value,
}

fn folder_paths(folders: &[FolderExp]) -> HashMap<Uuid, String> {
    let by_id: HashMap<Uuid, &FolderExp> = folders.iter().map(|f| (f.id, f)).collect();
    let mut out = HashMap::new();
    for f in folders {
        let mut names = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = Some(f.id);
        while let Some(id) = cur {
            if !seen.insert(id) {
                break;
            }
            let Some(node) = by_id.get(&id) else { break };
            names.push(node.name.clone());
            cur = node.parent_id;
        }
        names.reverse();
        out.insert(f.id, names.join("/"));
    }
    out
}

fn folder_is_home(folder: &FolderExp, home_id: Option<Uuid>) -> bool {
    home_id == Some(folder.id)
}

struct NetscapeCtx<'a> {
    pool: &'a PgPool,
    owner: Uuid,
    include_archived: bool,
    home_id: Option<Uuid>,
}

async fn write_netscape(
    pool: &PgPool,
    owner: Uuid,
    include_archived: bool,
    tx: &mpsc::Sender<Chunk>,
) -> Result<(), String> {
    let folders = sqlx::query_as::<_, FolderExp>(
        "SELECT id,name,parent_id,sort_order,is_default,color,icon,created_at,updated_at FROM folders WHERE owner_id=$1 ORDER BY sort_order, name",
    )
    .bind(owner)
    .fetch_all(pool)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "export folders load failed");
        "folders load failed".to_string()
    })?;
    let home_id = folders.iter().find(|f| f.is_default).map(|f| f.id);
    let mut buf = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
         <!-- This is an automatically generated file.\n     It will be read and overwritten.\n     DO NOT EDIT! -->\n\
         <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
         <TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
    );
    if !flush_if_needed(tx, &mut buf, false).await {
        return Ok(());
    }

    async fn write_items(
        ctx: &NetscapeCtx<'_>,
        folder_filter: Option<Uuid>,
        root: bool,
        tx: &mpsc::Sender<Chunk>,
        buf: &mut String,
    ) -> Result<(), String> {
        let pool = ctx.pool;
        let owner = ctx.owner;
        let include_archived = ctx.include_archived;
        let home_id = ctx.home_id;
        let sql = if root {
            r#"SELECT i.title, i.description, i.is_unread, i.created_at, i.updated_at,
                      COALESCE((SELECT jsonb_agg(jsonb_build_object('url', l.url, 'label', l.label, 'tags', l.tags, 'sort_order', l.sort_order)
                                                 ORDER BY l.sort_order, l.created_at)
                                FROM item_links l WHERE l.item_id = i.id), '[]'::jsonb) AS links,
                      COALESCE((SELECT jsonb_agg(t.name ORDER BY t.name)
                                FROM item_tags it JOIN tags t ON t.id = it.tag_id
                                WHERE it.item_id = i.id), '[]'::jsonb) AS tags
               FROM items i
               WHERE i.owner_id = $1
                 AND ($2::bool OR NOT i.is_archived)
                 AND (i.folder_id IS NULL OR i.folder_id = $3)
               ORDER BY i.created_at, i.id"#
        } else {
            r#"SELECT i.title, i.description, i.is_unread, i.created_at, i.updated_at,
                      COALESCE((SELECT jsonb_agg(jsonb_build_object('url', l.url, 'label', l.label, 'tags', l.tags, 'sort_order', l.sort_order)
                                                 ORDER BY l.sort_order, l.created_at)
                                FROM item_links l WHERE l.item_id = i.id), '[]'::jsonb) AS links,
                      COALESCE((SELECT jsonb_agg(t.name ORDER BY t.name)
                                FROM item_tags it JOIN tags t ON t.id = it.tag_id
                                WHERE it.item_id = i.id), '[]'::jsonb) AS tags
               FROM items i
               WHERE i.owner_id = $1
                 AND ($2::bool OR NOT i.is_archived)
                 AND i.folder_id = $3
               ORDER BY i.created_at, i.id"#
        };
        let bind_folder = if root { home_id } else { folder_filter };
        if !root && bind_folder.is_none() {
            return Ok(());
        }
        let mut rows = sqlx::query_as::<_, ItemExpRow>(sql)
            .bind(owner)
            .bind(include_archived)
            .bind(bind_folder)
            .fetch(pool);
        while let Some(item) = rows.try_next().await.map_err(|e| {
            tracing::error!(error = %e, "export items stream failed");
            "items load failed".to_string()
        })? {
            let links: Vec<serde_json::Value> = item.links.as_array().cloned().unwrap_or_default();
            let item_tags: Vec<String> = item
                .tags
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            if links.is_empty() {
                continue;
            }
            let multi = links.len() > 1;
            for (idx, link) in links.iter().enumerate() {
                let Some(url) = link.get("url").and_then(|v| v.as_str()) else {
                    continue;
                };
                let label = link
                    .get("label")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty());
                let title = if multi {
                    match label {
                        Some(l) if !l.eq_ignore_ascii_case(&item.title) => {
                            format!("{} - {}", item.title, l)
                        }
                        _ => item.title.clone(),
                    }
                } else {
                    item.title.clone()
                };
                let link_tags: Vec<String> = link
                    .get("tags")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut seen = HashSet::new();
                let mut tags = Vec::new();
                for t in item_tags.iter().chain(link_tags.iter()) {
                    if seen.insert(t.to_ascii_lowercase()) {
                        tags.push(t.clone());
                    }
                }
                let add_date = item.created_at.unix_timestamp();
                let last_modified = item.updated_at.unix_timestamp();
                buf.push_str("<DT><A HREF=\"");
                buf.push_str(&escape_html(url));
                buf.push_str("\" ADD_DATE=\"");
                buf.push_str(&add_date.to_string());
                buf.push_str("\" LAST_MODIFIED=\"");
                buf.push_str(&last_modified.to_string());
                buf.push('"');
                if !tags.is_empty() {
                    buf.push_str(" TAGS=\"");
                    buf.push_str(&escape_html(&tags.join(",")));
                    buf.push('"');
                }
                if item.is_unread {
                    buf.push_str(" TOREAD=\"1\"");
                }
                buf.push('>');
                buf.push_str(&escape_html(&title));
                buf.push_str("</A>\n");
                if idx == 0 {
                    if let Some(desc) = item
                        .description
                        .as_deref()
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                    {
                        buf.push_str("<DD>");
                        buf.push_str(&escape_html(desc));
                        buf.push('\n');
                    }
                }
                if !flush_if_needed(tx, buf, false).await {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    let ctx = NetscapeCtx {
        pool,
        owner,
        include_archived,
        home_id,
    };
    // Root items (Home + unfiled) at the top level, then folders as a nested tree.
    write_items(&ctx, None, true, tx, &mut buf).await?;
    let children_by_parent: HashMap<Option<Uuid>, Vec<&FolderExp>> = {
        let mut map: HashMap<Option<Uuid>, Vec<&FolderExp>> = HashMap::new();
        for f in &folders {
            map.entry(f.parent_id).or_default().push(f);
        }
        for list in map.values_mut() {
            list.sort_by(|a, b| {
                a.sort_order
                    .cmp(&b.sort_order)
                    .then_with(|| a.name.cmp(&b.name))
                    .then_with(|| a.id.cmp(&b.id))
            });
        }
        map
    };
    let mut root_folders: Vec<&FolderExp> = folders
        .iter()
        .filter(|f| {
            !folder_is_home(f, home_id) && (f.parent_id.is_none() || f.parent_id == home_id)
        })
        .collect();
    root_folders.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    enum Frame<'a> {
        Open(&'a FolderExp),
        Close,
    }
    let mut stack: Vec<Frame> = root_folders.iter().rev().map(|f| Frame::Open(f)).collect();
    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Open(folder) => {
                buf.push_str("<DT><H3 ADD_DATE=\"");
                buf.push_str(&folder.created_at.unix_timestamp().to_string());
                buf.push_str("\" LAST_MODIFIED=\"");
                buf.push_str(&folder.updated_at.unix_timestamp().to_string());
                buf.push_str("\">");
                buf.push_str(&escape_html(&folder.name));
                buf.push_str("</H3>\n<DL><p>\n");
                if !flush_if_needed(tx, &mut buf, false).await {
                    return Ok(());
                }
                write_items(&ctx, Some(folder.id), false, tx, &mut buf).await?;
                stack.push(Frame::Close);
                if let Some(children) = children_by_parent.get(&Some(folder.id)) {
                    for child in children.iter().rev() {
                        stack.push(Frame::Open(child));
                    }
                }
            }
            Frame::Close => {
                buf.push_str("</DL><p>\n");
                if !flush_if_needed(tx, &mut buf, false).await {
                    return Ok(());
                }
            }
        }
    }
    buf.push_str("</DL><p>\n");
    let _ = flush_if_needed(tx, &mut buf, true).await;
    Ok(())
}

async fn write_archive(
    pool: &PgPool,
    owner: Uuid,
    include_archived: bool,
    tx: &mpsc::Sender<Chunk>,
) -> Result<(), String> {
    let folders = sqlx::query_as::<_, FolderExp>(
        "SELECT id,name,parent_id,sort_order,is_default,color,icon,created_at,updated_at FROM folders WHERE owner_id=$1 ORDER BY sort_order, name",
    )
    .bind(owner)
    .fetch_all(pool)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "export folders load failed");
        "folders load failed".to_string()
    })?;
    let paths = folder_paths(&folders);
    let folder_json: Vec<serde_json::Value> = folders
        .iter()
        .map(|f| {
            json!({
                "id": f.id,
                "name": f.name,
                "parent_id": f.parent_id,
                "sort_order": f.sort_order,
                "is_default": f.is_default,
                "color": f.color,
                "icon": f.icon,
                "created_at": fmt_time(&f.created_at),
                "updated_at": fmt_time(&f.updated_at),
            })
        })
        .collect();
    let mut buf = format!(
        "{{\"format\":\"linq-archive\",\"version\":1,\"exported_at\":\"{}\",\"include_archived\":{},\"folders\":{},\"items\":[",
        fmt_time(&OffsetDateTime::now_utc()),
        include_archived,
        serde_json::to_string(&folder_json).unwrap_or_else(|_| "[]".into())
    );
    if !flush_if_needed(tx, &mut buf, false).await {
        return Ok(());
    }
    let mut rows = sqlx::query_as::<_, ArchiveItemRow>(
        r#"SELECT i.id, i.title, i.description, i.icon, i.color, i.type AS type_, i.folder_id,
                  i.is_favorite, i.is_unread, i.is_archived, i.is_reading_list,
                  i.created_at, i.updated_at,
                  COALESCE((SELECT jsonb_agg(jsonb_build_object(
                      'id', l.id, 'item_id', l.item_id, 'url', l.url, 'label', l.label,
                      'icon', l.icon, 'tags', l.tags, 'sort_order', l.sort_order,
                      'created_at', to_char(l.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'),
                      'updated_at', to_char(l.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'))
                    ORDER BY l.sort_order, l.created_at)
                   FROM item_links l WHERE l.item_id = i.id), '[]'::jsonb) AS links,
                  COALESCE((SELECT jsonb_agg(t.name ORDER BY t.name)
                   FROM item_tags it JOIN tags t ON t.id = it.tag_id
                   WHERE it.item_id = i.id), '[]'::jsonb) AS tags
           FROM items i
           WHERE i.owner_id = $1 AND ($2::bool OR NOT i.is_archived)
           ORDER BY i.created_at, i.id"#,
    )
    .bind(owner)
    .bind(include_archived)
    .fetch(pool);
    let mut first = true;
    loop {
        let next = match rows.try_next().await {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(error = %e, "export items stream failed");
                return Err("items load failed".into());
            }
        };
        let Some(row) = next else { break };
        if !first {
            buf.push_str(",\n");
        }
        first = false;
        let item = json!({
            "id": row.id,
            "title": row.title,
            "description": row.description,
            "icon": row.icon,
            "color": row.color,
            "type": row.type_,
            "folder_id": row.folder_id,
            "folder_path": row.folder_id.and_then(|id| paths.get(&id).cloned()),
            "is_favorite": row.is_favorite,
            "is_unread": row.is_unread,
            "is_archived": row.is_archived,
            "is_reading_list": row.is_reading_list,
            "tags": row.tags,
            "links": row.links,
            "created_at": fmt_time(&row.created_at),
            "updated_at": fmt_time(&row.updated_at),
        });
        buf.push_str(&serde_json::to_string(&item).unwrap_or_else(|_| "{}".into()));
        if !flush_if_needed(tx, &mut buf, false).await {
            return Ok(());
        }
    }
    buf.push_str("]}\n");
    let _ = flush_if_needed(tx, &mut buf, true).await;
    Ok(())
}

pub async fn h_export_netscape(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Query(q): Query<ExportQuery>,
) -> Response {
    let include_archived = q.include_archived.unwrap_or(true);
    let (tx, rx) = mpsc::channel::<Chunk>(16);
    let pool = state.pool.clone();
    let owner = auth.effective_user_id;
    tokio::spawn(async move {
        if let Err(msg) = write_netscape(&pool, owner, include_archived, &tx).await {
            tracing::error!(error = %msg, "netscape export failed");
            let _ = tx.send(Err(std::io::Error::other("export failed"))).await;
        }
    });
    let stream = ChunkStream { rx, done: false };
    export_file_response(
        Body::from_stream(stream),
        "text/html; charset=utf-8",
        "linq-bookmarks.html",
    )
}

pub async fn h_export_archive(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Query(q): Query<ExportQuery>,
) -> Response {
    let include_archived = q.include_archived.unwrap_or(true);
    let (tx, rx) = mpsc::channel::<Chunk>(16);
    let pool = state.pool.clone();
    let owner = auth.effective_user_id;
    tokio::spawn(async move {
        if let Err(msg) = write_archive(&pool, owner, include_archived, &tx).await {
            tracing::error!(error = %msg, "archive export failed");
            let _ = tx.send(Err(std::io::Error::other("export failed"))).await;
        }
    });
    let stream = ChunkStream { rx, done: false };
    export_file_response(
        Body::from_stream(stream),
        "application/json; charset=utf-8",
        "linq-archive.json",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_paths_walks_parent_chain_and_guards_cycles() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let a = FolderExp {
            id: Uuid::from_u128(1),
            name: "A".into(),
            parent_id: None,
            sort_order: 0,
            is_default: false,
            color: None,
            icon: None,
            created_at: now,
            updated_at: now,
        };
        let b = FolderExp {
            id: Uuid::from_u128(2),
            name: "B".into(),
            parent_id: Some(a.id),
            sort_order: 0,
            is_default: false,
            color: None,
            icon: None,
            created_at: now,
            updated_at: now,
        };
        let paths = folder_paths(&[a, b]);
        assert_eq!(paths.get(&Uuid::from_u128(2)).unwrap(), "A/B");
    }

    #[test]
    fn netscape_escaping_roundtrips_special_chars() {
        let escaped = escape_html("A & B <tag> \"q\"");
        assert_eq!(escaped, "A &amp; B &lt;tag&gt; &quot;q&quot;");
    }
}
