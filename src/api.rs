use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderValue, StatusCode},
    response::IntoResponse,
    Extension, Json,
};
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::{AppState, AuthUser};
use crate::models::*;

pub fn norm_tags(v: Option<Vec<String>>) -> Vec<String> {
    v.unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn detect_type(url: &str) -> String {
    if let Ok(u) = url::Url::parse(url) {
        let segs: Vec<&str> = u
            .path_segments()
            .map(|s| s.filter(|x| !x.is_empty()).collect())
            .unwrap_or_default();
        if segs.len() <= 1 {
            return "app".to_string();
        }
        return "link".to_string();
    }
    "app".to_string()
}

/// Ensure a stored URL always carries a scheme. IP addresses and localhost
/// default to http, everything else defaults to https, existing schemes win.
pub fn normalize_url(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return s.to_string();
    }
    let without_slashes = s.trim_start_matches("//");
    let authority = without_slashes
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_slashes);
    let host = if authority.starts_with('[') {
        authority
            .split(']')
            .next()
            .map(|h| format!("{}]", h))
            .unwrap_or_else(|| authority.to_string())
    } else {
        authority.split(':').next().unwrap_or(authority).to_string()
    };
    let host_trimmed = host.trim_start_matches('[').trim_end_matches(']');
    let is_ipv4 = host_trimmed.split('.').count() == 4
        && host_trimmed
            .split('.')
            .all(|p| !p.is_empty() && p.parse::<u8>().is_ok());
    let is_ipv6 = host.starts_with('[') || host_trimmed.matches(':').count() >= 2;
    let is_localhost = host_trimmed.eq_ignore_ascii_case("localhost");
    let scheme = if is_ipv4 || is_ipv6 || is_localhost {
        "http"
    } else {
        "https"
    };
    format!("{}://{}", scheme, without_slashes)
}

pub fn guess_icon(url: &str, title: &str) -> String {
    let t = format!("{} {}", url, title).to_lowercase();
    let hosts: &[(&str, &str)] = &[
        ("youtube", "youtube"),
        ("youtu.be", "youtube"),
        ("github", "github"),
        ("gitlab", "gitlab"),
        ("reddit", "message-circle"),
        ("twitter", "twitter"),
        ("x.com", "twitter"),
        ("discord", "message-circle"),
        ("slack", "slack"),
        ("plex", "play"),
        ("jellyfin", "play"),
        ("sonarr", "tv"),
        ("radarr", "film"),
        ("torrent", "download"),
        ("immich", "image"),
        ("nextcloud", "cloud"),
        ("hass", "home"),
        ("home assistant", "home"),
        ("portainer", "container"),
        ("docker", "container"),
        ("k8s", "container"),
        ("grafana", "activity"),
        ("prometheus", "activity"),
        ("uptime", "activity"),
        ("tailscale", "shield"),
        ("jlever", "shield"),
        ("vault", "key"),
        ("authentik", "key"),
        ("zitadel", "key"),
        ("jellyseerr", "tv"),
        ("smb", "hard-drive"),
        ("nas", "hard-drive"),
        ("synology", "hard-drive"),
        ("photos", "image"),
        ("spotify", "music"),
        ("music", "music"),
        ("youtube music", "music"),
        ("ai", "sparkles"),
        ("openai", "sparkles"),
        ("claude", "sparkles"),
        ("ollama", "cpu"),
        ("mail", "mail"),
        ("gmail", "mail"),
        ("outlook", "mail"),
        ("drive", "cloud"),
        ("dropbox", "cloud"),
        ("wiki", "book"),
        ("docs", "book"),
        ("maps", "map"),
        ("google maps", "map"),
        ("bank", "landmark"),
        ("finance", "landmark"),
        ("cal", "calendar"),
        ("food", "utensils"),
        ("shop", "shopping-bag"),
    ];
    for (k, icon) in hosts {
        if t.contains(k) {
            return icon.to_string();
        }
    }
    "globe".to_string()
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn tokenize(s: &str) -> Vec<String> {
    s.split(|c: char| {
        c.is_whitespace()
            || c == '.'
            || c == '/'
            || c == '-'
            || c == '_'
            || c == '@'
            || c == ':'
            || c == '?'
            || c == '&'
            || c == '='
            || c == '+'
            || c == '~'
            || c == '#'
    })
    .filter(|t| !t.is_empty())
    .map(|t| t.to_lowercase())
    .collect()
}

fn token_sim(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    // Only prefix matches earn the substring bonus. A short word buried inside a
    // longer query ("host" inside "notarealhost") should not match.
    let short = if a.len() <= b.len() { a } else { b };
    let long = if a.len() <= b.len() { b } else { a };
    if short.len() >= 3 && long.starts_with(short) {
        return 0.6 + 0.4 * (short.len() as f64 / long.len() as f64);
    }
    let d = levenshtein(a, b) as f64;
    let maxlen = a.len().max(b.len()).max(1) as f64;
    1.0 - d / maxlen
}

pub fn fuzzy_score(query: &str, text: &str) -> f64 {
    let q = query.to_lowercase();
    let t = text.to_lowercase();
    if q.is_empty() {
        return 0.0;
    }
    if t.contains(&q) {
        return 1.0;
    }
    let q_tokens = tokenize(&q);
    let t_tokens = tokenize(&t);
    if q_tokens.is_empty() || t_tokens.is_empty() {
        return 0.0;
    }
    if q_tokens.len() == 1 {
        // Single-word behavior is unchanged: best token similarity, with the
        // whole-string Levenshtein fallback for short text.
        let mut best = 0.0f64;
        for tt in &t_tokens {
            best = best.max(token_sim(&q_tokens[0], tt));
        }
        let d = levenshtein(&q, &t) as f64;
        let maxlen = q.len().max(t.len()).max(1) as f64;
        return best.max(1.0 - d / maxlen);
    }
    // Multi-word: OR the tokens. An item matches when any token matches any
    // word, and the score prefers coverage (both tokens beats one) while exact
    // and prefix matches still beat fuzzy ones. The cutoff is applied to the
    // best token, so a query of one real word plus junk still finds the real
    // word but junk alone cannot carry a result. No whole-string Levenshtein
    // fallback here: comparing a multi-word phrase to a whole haystack is noise.
    let mut best = 0.0f64;
    let mut sum = 0.0f64;
    for qt in &q_tokens {
        let mut tb = 0.0f64;
        for tt in &t_tokens {
            tb = tb.max(token_sim(qt, tt));
        }
        if tb > 0.55 {
            sum += tb;
        }
        if tb > best {
            best = tb;
        }
    }
    if best <= 0.55 {
        return 0.0;
    }
    let mean = sum / q_tokens.len() as f64;
    0.5 * best + 0.5 * mean
}

/// First `max` chars without splitting a UTF-8 code point.
fn clip(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// Score one item against a lowercased query. Shared by the HTTP and MCP
/// search paths so their ranking stays identical.
pub fn score_item(ql: &str, item: &Item) -> f64 {
    let mut best = fuzzy_score(ql, &item.title);
    if let Some(d) = &item.description {
        // Long descriptions are rare and Levenshtein over kilobytes is waste.
        best = best.max(fuzzy_score(ql, clip(d, 512)) * 0.9);
    }
    best = best.max(
        item.tags
            .iter()
            .map(|t| fuzzy_score(ql, t))
            .fold(0.0f64, f64::max)
            * 0.95,
    );
    if let Some(f) = &item.folder_name {
        best = best.max(fuzzy_score(ql, f) * 0.8);
    }
    if item.icon.eq_ignore_ascii_case(ql) {
        best = best.max(1.0);
    }
    if item.type_.eq_ignore_ascii_case(ql) {
        best = best.max(1.0);
    }
    for l in &item.links {
        best = best.max(fuzzy_score(ql, clip(&l.url, 512)));
        if let Some(lb) = &l.label {
            best = best.max(fuzzy_score(ql, clip(lb, 256)));
        }
        if let Some(li) = &l.icon {
            if li.eq_ignore_ascii_case(ql) {
                best = best.max(1.0);
            }
        }
        best = best.max(
            l.tags
                .iter()
                .map(|t| fuzzy_score(ql, t))
                .fold(0.0f64, f64::max),
        );
    }
    // Cross field match: every query token can land in a different field.
    let mut hay = format!(
        "{} {} {}",
        item.title,
        item.description.as_deref().unwrap_or(""),
        item.folder_name.as_deref().unwrap_or("")
    );
    for t in &item.tags {
        hay.push(' ');
        hay.push_str(t);
    }
    for l in &item.links {
        hay.push(' ');
        hay.push_str(&l.url);
        if let Some(lb) = &l.label {
            hay.push(' ');
            hay.push_str(lb);
        }
        for t in &l.tags {
            hay.push(' ');
            hay.push_str(t);
        }
    }
    best.max(fuzzy_score(ql, clip(&hay, 1024)))
}

pub async fn ensure_tag(pool: &PgPool, owner_id: Uuid, name: &str) -> Option<Uuid> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    sqlx::query_scalar::<_, Uuid>(
        r#"
        INSERT INTO tags (id, owner_id, name) VALUES (gen_random_uuid(), $1, $2)
        ON CONFLICT (owner_id, name) DO UPDATE SET name=excluded.name RETURNING id
    "#,
    )
    .bind(owner_id)
    .bind(name)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

pub async fn ensure_folder(pool: &PgPool, owner_id: Uuid, name: &str) -> Option<Uuid> {
    crate::folders::ensure_folder(pool, owner_id, name).await
}

pub async fn fetch_item(pool: &PgPool, owner_id: Uuid, id: Uuid) -> Option<Item> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        folder_id: Option<Uuid>,
        folder_name: Option<String>,
        title: String,
        description: Option<String>,
        icon: String,
        color: String,
        type_: String,
        is_favorite: bool,
        is_unread: bool,
        is_archived: bool,
        is_reading_list: bool,
        created_at: time::OffsetDateTime,
        updated_at: time::OffsetDateTime,
    }
    let row = sqlx::query_as::<_, Row>(
        r#"
        SELECT i.id, i.folder_id, f.name as folder_name, i.title, i.description, i.icon, i.color,
               i.type as "type_", i.is_favorite, i.is_unread, i.is_archived, i.is_reading_list, i.created_at, i.updated_at
        FROM items i LEFT JOIN folders f ON f.id=i.folder_id WHERE i.id=$1 AND i.owner_id=$2
    "#,
    )
    .bind(id)
    .bind(owner_id)
    .fetch_optional(pool)
    .await
    .ok()??;
    #[derive(sqlx::FromRow)]
    struct LinkRow {
        id: Uuid,
        item_id: Uuid,
        url: String,
        label: Option<String>,
        icon: Option<String>,
        tags: Vec<String>,
        sort_order: i32,
    }
    let links = sqlx::query_as::<_, LinkRow>("SELECT id,item_id,url,label,icon,tags,sort_order FROM item_links WHERE item_id=$1 ORDER BY sort_order, created_at").bind(id).fetch_all(pool).await.unwrap_or_default();
    let tags: Vec<String> = sqlx::query_scalar("SELECT t.name FROM tags t JOIN item_tags it ON it.tag_id=t.id WHERE it.item_id=$1 ORDER BY t.name").bind(id).fetch_all(pool).await.unwrap_or_default();
    Some(Item {
        id: row.id,
        folder_id: row.folder_id,
        folder_name: row.folder_name,
        title: row.title,
        description: row.description,
        icon: row.icon,
        color: row.color,
        type_: row.type_,
        is_favorite: row.is_favorite,
        is_unread: row.is_unread,
        is_archived: row.is_archived,
        is_reading_list: row.is_reading_list,
        tags,
        links: links
            .into_iter()
            .map(|l| ItemLink {
                id: l.id,
                item_id: l.item_id,
                url: l.url,
                label: l.label,
                icon: l.icon,
                tags: l.tags,
                sort_order: l.sort_order,
            })
            .collect(),
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    id: Uuid,
    folder_id: Option<Uuid>,
    folder_name: Option<String>,
    title: String,
    description: Option<String>,
    icon: String,
    color: String,
    type_: String,
    is_favorite: bool,
    is_unread: bool,
    is_archived: bool,
    is_reading_list: bool,
    created_at: time::OffsetDateTime,
    updated_at: time::OffsetDateTime,
}

/// Load links and tags for an already-selected set of item rows, then assemble
/// the API representation. Kept separate so search can hydrate a bounded
/// candidate set instead of the whole library.
async fn hydrate_items(pool: &PgPool, rows: Vec<ItemRow>) -> Vec<Item> {
    if rows.is_empty() {
        return Vec::new();
    }
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    #[derive(sqlx::FromRow)]
    struct LinkRow {
        id: Uuid,
        item_id: Uuid,
        url: String,
        label: Option<String>,
        icon: Option<String>,
        tags: Vec<String>,
        sort_order: i32,
    }
    let link_rows = sqlx::query_as::<_, LinkRow>(
        "SELECT id,item_id,url,label,icon,tags,sort_order FROM item_links WHERE item_id = ANY($1) ORDER BY item_id, sort_order, created_at",
    )
    .bind(&ids)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    #[derive(sqlx::FromRow)]
    struct TagRow {
        item_id: Uuid,
        name: String,
    }
    let tag_rows = sqlx::query_as::<_, TagRow>(
        "SELECT it.item_id, t.name FROM item_tags it JOIN tags t ON t.id=it.tag_id WHERE it.item_id = ANY($1) ORDER BY it.item_id, t.name",
    )
    .bind(&ids)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let mut links_by: std::collections::HashMap<Uuid, Vec<ItemLink>> =
        std::collections::HashMap::new();
    for l in link_rows {
        links_by.entry(l.item_id).or_default().push(ItemLink {
            id: l.id,
            item_id: l.item_id,
            url: l.url,
            label: l.label,
            icon: l.icon,
            tags: l.tags,
            sort_order: l.sort_order,
        });
    }
    let mut tags_by: std::collections::HashMap<Uuid, Vec<String>> =
        std::collections::HashMap::new();
    for t in tag_rows {
        tags_by.entry(t.item_id).or_default().push(t.name);
    }
    rows.into_iter()
        .map(|r| Item {
            id: r.id,
            folder_id: r.folder_id,
            folder_name: r.folder_name,
            title: r.title,
            description: r.description,
            icon: r.icon,
            color: r.color,
            type_: r.type_,
            is_favorite: r.is_favorite,
            is_unread: r.is_unread,
            is_archived: r.is_archived,
            is_reading_list: r.is_reading_list,
            tags: tags_by.remove(&r.id).unwrap_or_default(),
            links: links_by.remove(&r.id).unwrap_or_default(),
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
        .collect()
}

async fn load_items_by_ids(pool: &PgPool, owner_id: Uuid, ids: &[Uuid]) -> Vec<Item> {
    if ids.is_empty() {
        return Vec::new();
    }
    let rows = sqlx::query_as::<_, ItemRow>(
        r#"
        SELECT i.id, i.folder_id, f.name as folder_name, i.title, i.description, i.icon, i.color,
               i.type as "type_", i.is_favorite, i.is_unread, i.is_archived, i.is_reading_list, i.created_at, i.updated_at
        FROM items i LEFT JOIN folders f ON f.id=i.folder_id
        WHERE i.owner_id=$1 AND i.id = ANY($2)
    "#,
    )
    .bind(owner_id)
    .bind(ids)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    hydrate_items(pool, rows).await
}

/// Shared read-later filter contract for list and search endpoints.
/// Absent archived (or false) excludes archived items; true returns archived only.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReadFilter {
    pub unread: Option<bool>,
    pub archived: Option<bool>,
    pub reading_list: Option<bool>,
}

impl ReadFilter {
    pub fn new(unread: Option<bool>, archived: Option<bool>, reading_list: Option<bool>) -> Self {
        Self {
            unread,
            archived,
            reading_list,
        }
    }
    pub fn archived_only(self) -> bool {
        self.archived.unwrap_or(false)
    }
}

pub async fn list_items(
    pool: &PgPool,
    owner_id: Uuid,
    folder_filter: Option<Uuid>,
    type_filter: Option<String>,
    tag_filter: Option<String>,
    fav_only: bool,
    read_filter: ReadFilter,
) -> Vec<Item> {
    let archived = read_filter.archived_only();
    let unread_filter = read_filter.unread;
    // Constant query count: items, then links and tags for those ids, grouped in
    // Rust. The tag filter runs in SQL so it never loads rows it would discard.
    let rows = sqlx::query_as::<_, ItemRow>(
        r#"
        SELECT i.id, i.folder_id, f.name as folder_name, i.title, i.description, i.icon, i.color,
               i.type as "type_", i.is_favorite, i.is_unread, i.is_archived, i.is_reading_list, i.created_at, i.updated_at
        FROM items i LEFT JOIN folders f ON f.id=i.folder_id
        WHERE i.owner_id=$1
          AND ($2::uuid IS NULL OR i.folder_id=$2)
          AND ($3::text IS NULL OR i.type=$3)
          AND ($4::bool=false OR i.is_favorite=true)
          AND ($5::text IS NULL
               OR EXISTS (SELECT 1 FROM item_tags it JOIN tags t ON t.id=it.tag_id
                          WHERE it.item_id=i.id AND lower(t.name)=lower($5))
               OR EXISTS (SELECT 1 FROM item_links l, unnest(l.tags) AS lt(tag)
                          WHERE l.item_id=i.id AND lower(lt.tag)=lower($5)))
          AND ($6::bool IS NULL OR i.is_unread=$6)
          AND i.is_archived=$7
          AND ($8::bool IS NULL OR i.is_reading_list=$8)
        ORDER BY i.is_favorite DESC, i.updated_at DESC
    "#,
    )
    .bind(owner_id)
    .bind(folder_filter)
    .bind(type_filter.as_deref())
    .bind(fav_only)
    .bind(tag_filter.as_deref())
    .bind(unread_filter)
    .bind(archived)
    .bind(read_filter.reading_list)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    hydrate_items(pool, rows).await
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub folder: Option<Uuid>,
    #[serde(rename = "type")]
    pub type_: Option<String>,
    pub tag: Option<String>,
    pub favorite: Option<bool>,
    pub unread: Option<bool>,
    pub archived: Option<bool>,
    pub reading_list: Option<bool>,
}

pub async fn h_list_items(
    Query(q): Query<ListQuery>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    let items = list_items(
        &state.pool,
        auth.effective_user_id,
        q.folder,
        q.type_,
        q.tag,
        q.favorite.unwrap_or(false),
        ReadFilter::new(q.unread, q.archived, q.reading_list),
    )
    .await;
    Json(serde_json::json!({"items": items, "count": items.len()}))
}

pub async fn h_get_item(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    match fetch_item(&state.pool, auth.effective_user_id, id).await {
        Some(item) => (StatusCode::OK, Json(serde_json::json!({"item": item}))).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error": "not found"})),
        )
            .into_response(),
    }
}

pub async fn h_create_item(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<CreateItemInput>,
) -> impl IntoResponse {
    let owner = auth.effective_user_id;
    // resolve folder
    let folder_id: Option<Uuid> = if let Some(fid) = input.folder_id {
        // verify ownership
        let ok: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM folders WHERE id=$1 AND owner_id=$2")
                .bind(fid)
                .bind(owner)
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten();
        match ok {
            Some(x) => Some(x),
            None => crate::auth::default_folder_id(&state.pool, owner).await,
        }
    } else if let Some(fname) = input.folder_name {
        ensure_folder(&state.pool, owner, &fname).await
    } else {
        crate::auth::default_folder_id(&state.pool, owner).await
    };
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"title required"})),
        )
            .into_response();
    }
    let links = input.links.unwrap_or_default();
    let url0 = if !links.is_empty() {
        normalize_url(&links[0].url)
    } else {
        normalize_url(input.url.as_deref().unwrap_or(""))
    };
    let type_ = input.type_.clone().unwrap_or_else(|| {
        if !url0.is_empty() {
            detect_type(&url0)
        } else {
            "app".to_string()
        }
    });
    let icon = input.icon.clone().unwrap_or_else(|| {
        if !url0.is_empty() {
            guess_icon(&url0, &title)
        } else {
            "globe".to_string()
        }
    });
    let color = input.color.clone().unwrap_or_else(|| "#0a0a0a".to_string());
    let is_unread = input.is_unread.unwrap_or(true);
    let is_archived = input.is_archived.unwrap_or(false);
    let is_reading_list = input.is_reading_list.unwrap_or(false);
    let id = Uuid::new_v4();
    let tx = state.pool.begin().await.unwrap();
    let mut tx = tx;
    if let Err(e) = sqlx::query(r#"INSERT INTO items (id, owner_id, folder_id, title, description, icon, color, type, is_unread, is_archived, is_reading_list) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)"#).bind(id).bind(owner).bind(folder_id).bind(&title).bind(input.description.as_deref()).bind(&icon).bind(&color).bind(&type_).bind(is_unread).bind(is_archived).bind(is_reading_list).execute(&mut *tx).await {
        let _ = tx.rollback().await;
        tracing::error!(error = %e, "create item failed");
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error": "internal server error"}))).into_response();
    }
    for tag in norm_tags(input.tags.clone()) {
        if let Some(tid) = ensure_tag(&state.pool, owner, &tag).await {
            let _ = sqlx::query(
                "INSERT INTO item_tags (item_id, tag_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(tid)
            .execute(&mut *tx)
            .await;
        }
    }
    // links: if empty links but url provided, synthesize
    let mut all_links = links;
    if all_links.is_empty() {
        if let Some(u) = input.url {
            if !u.trim().is_empty() {
                all_links.push(CreateLinkInput {
                    url: u,
                    label: None,
                    icon: None,
                    tags: None,
                });
            }
        }
    }
    for (idx, l) in all_links.iter().enumerate() {
        let url = normalize_url(&l.url);
        if url.is_empty() {
            continue;
        }
        let tags = norm_tags(l.tags.clone());
        let tags_text = tags.join(" ");
        let _ = sqlx::query(r#"INSERT INTO item_links (id, item_id, url, label, icon, tags, tags_text, sort_order) VALUES (gen_random_uuid(),$1,$2,$3,$4,$5,$6,$7) ON CONFLICT (item_id, url) DO UPDATE SET label=excluded.label, icon=excluded.icon, tags=excluded.tags, tags_text=excluded.tags_text, updated_at=now()"#)
            .bind(id).bind(&url).bind(l.label.as_deref()).bind(l.icon.as_deref()).bind(&tags).bind(&tags_text).bind(idx as i32).execute(&mut *tx).await;
    }
    let _ = tx.commit().await;
    state.metrics.inc1("items_created_total");
    match fetch_item(&state.pool, owner, id).await {
        Some(item) => {
            (StatusCode::CREATED, Json(serde_json::json!({"item": item}))).into_response()
        }
        None => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error":"create failed"})),
        )
            .into_response(),
    }
}

pub async fn h_quick_create(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<QuickCreateInput>,
) -> impl IntoResponse {
    let url = normalize_url(&input.url);
    if url.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"url required"})),
        )
            .into_response();
    }
    // basic validation: require scheme or host
    let title = match input
        .title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
    {
        Some(t) => t,
        None => {
            let host = if let Ok(u) = url::Url::parse(&url) {
                u.host_str()
                    .map(|h| h.trim_start_matches("www.").to_string())
                    .unwrap_or(url.clone())
            } else {
                url.clone()
            };
            // Bounded best-effort page title fetch; never blocks the fallback
            // for long and never fails quick create.
            match tokio::time::timeout(
                std::time::Duration::from_secs(4),
                crate::preview::fetch_page_title(&url, state.config.preview_allow_private),
            )
            .await
            {
                Ok(Ok(t)) => t,
                _ => host,
            }
        }
    };
    let ci = CreateItemInput {
        title,
        description: input.description,
        icon: input.icon.clone().or_else(|| Some(guess_icon(&url, ""))),
        type_: input.type_.clone().or_else(|| Some(detect_type(&url))),
        color: input.color,
        folder_id: input.folder_id,
        folder_name: input.folder_name,
        tags: input.tags,
        is_unread: input.is_unread,
        is_archived: input.is_archived,
        is_reading_list: input.is_reading_list,
        links: Some(vec![CreateLinkInput {
            url: url.clone(),
            label: input.link_label,
            icon: input.link_icon,
            tags: input.link_tags,
        }]),
        url: Some(url),
    };
    h_create_item(State(state), Extension(auth), Json(ci))
        .await
        .into_response()
}

pub async fn h_update_item(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<UpdateItemInput>,
) -> impl IntoResponse {
    let owner = auth.effective_user_id;
    let existing = fetch_item(&state.pool, owner, id).await;
    if existing.is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"not found"})),
        )
            .into_response();
    }
    let ex = existing.unwrap();
    let title = input.title.unwrap_or(ex.title);
    let desc: Option<String> = input.description.clone().or(ex.description.clone());
    let icon = input.icon.unwrap_or(ex.icon);
    let color = input.color.unwrap_or(ex.color);
    let type_ = input.type_.unwrap_or(ex.type_);
    let is_fav = input.is_favorite.unwrap_or(ex.is_favorite);
    let is_unread = input.is_unread.unwrap_or(ex.is_unread);
    let is_archived = input.is_archived.unwrap_or(ex.is_archived);
    let is_reading_list = input.is_reading_list.unwrap_or(ex.is_reading_list);
    let folder_id: Option<Uuid> = if let Some(fid) = input.folder_id {
        let ok: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM folders WHERE id=$1 AND owner_id=$2")
                .bind(fid)
                .bind(owner)
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten();
        if ok.is_none() {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({"error":"not_found"})),
            )
                .into_response();
        }
        Some(fid)
    } else if let Some(fname) = input.folder_name {
        if ex.folder_id.is_some() && fname.trim() == ex.folder_name.as_deref().unwrap_or("") {
            ex.folder_id
        } else {
            ensure_folder(&state.pool, owner, &fname).await
        }
    } else {
        ex.folder_id
    };
    let _ = sqlx::query(r#"UPDATE items SET title=$1, description=$2, icon=$3, color=$4, type=$5, is_favorite=$6, folder_id=$7, is_unread=$8, is_archived=$9, is_reading_list=$10, updated_at=now() WHERE id=$11 AND owner_id=$12"#)
        .bind(&title).bind(desc.as_deref()).bind(&icon).bind(&color).bind(&type_).bind(is_fav).bind(folder_id).bind(is_unread).bind(is_archived).bind(is_reading_list).bind(id).bind(owner).execute(&state.pool).await;
    if let Some(tags) = input.tags {
        let _ = sqlx::query("DELETE FROM item_tags WHERE item_id=$1")
            .bind(id)
            .execute(&state.pool)
            .await;
        for tag in norm_tags(Some(tags)) {
            if let Some(tid) = ensure_tag(&state.pool, owner, &tag).await {
                let _ = sqlx::query(
                    "INSERT INTO item_tags (item_id, tag_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
                )
                .bind(id)
                .bind(tid)
                .execute(&state.pool)
                .await;
            }
        }
    }
    match fetch_item(&state.pool, owner, id).await {
        Some(item) => (StatusCode::OK, Json(serde_json::json!({"item": item}))).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"not found"})),
        )
            .into_response(),
    }
}

pub async fn h_delete_item(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    let r = sqlx::query("DELETE FROM items WHERE id=$1 AND owner_id=$2")
        .bind(id)
        .bind(auth.effective_user_id)
        .execute(&state.pool)
        .await;
    match r {
        Ok(res) if res.rows_affected() > 0 => {
            state.metrics.inc1("items_deleted_total");
            (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response()
        }
        _ => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"not found"})),
        )
            .into_response(),
    }
}

pub async fn h_add_link(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<CreateLinkInput>,
) -> impl IntoResponse {
    let url = normalize_url(&input.url);
    if url.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"url required"})),
        )
            .into_response();
    }
    let item = fetch_item(&state.pool, auth.effective_user_id, id).await;
    if item.is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"item not found"})),
        )
            .into_response();
    }
    let tags = norm_tags(input.tags);
    let tags_text = tags.join(" ");
    let tid = Uuid::new_v4();
    let _ = sqlx::query(r#"INSERT INTO item_links (id, item_id, url, label, icon, tags, tags_text, sort_order) VALUES ($1,$2,$3,$4,$5,$6,$7, (SELECT coalesce(max(sort_order),0)+1 FROM item_links WHERE item_id=$2)) ON CONFLICT (item_id, url) DO UPDATE SET label=excluded.label, icon=excluded.icon, tags=excluded.tags, tags_text=excluded.tags_text, updated_at=now() RETURNING id"#)
        .bind(tid).bind(id).bind(&url).bind(input.label.as_deref()).bind(input.icon.as_deref()).bind(&tags).bind(&tags_text).execute(&state.pool).await;
    match fetch_item(&state.pool, auth.effective_user_id, id).await {
        Some(item) => (StatusCode::OK, Json(serde_json::json!({"item": item}))).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"not found"})),
        )
            .into_response(),
    }
}

pub async fn h_delete_link(
    Path((id, link_id)): Path<(Uuid, Uuid)>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    let owned = fetch_item(&state.pool, auth.effective_user_id, id).await;
    if owned.is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"item not found"})),
        )
            .into_response();
    }
    let _ = sqlx::query("DELETE FROM item_links WHERE id=$1 AND item_id=$2")
        .bind(link_id)
        .bind(id)
        .execute(&state.pool)
        .await;
    match fetch_item(&state.pool, auth.effective_user_id, id).await {
        Some(item) => (StatusCode::OK, Json(serde_json::json!({"item": item}))).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"not found"})),
        )
            .into_response(),
    }
}

/// Owned link URL for a preview request, or None when the link is not the
/// caller's. Ownership is checked before any network work happens.
async fn owned_link_url(
    pool: &PgPool,
    owner_id: Uuid,
    item_id: Uuid,
    link_id: Uuid,
) -> Option<String> {
    sqlx::query_scalar(
        "SELECT l.url FROM item_links l JOIN items i ON i.id=l.item_id WHERE l.id=$1 AND l.item_id=$2 AND i.owner_id=$3",
    )
    .bind(link_id)
    .bind(item_id)
    .bind(owner_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

/// Fetch (or refresh) the OpenGraph thumbnail for one link. Explicit action
/// only: nothing calls this while rendering a list, so no card load can reach
/// a third-party host on its own.
pub async fn h_link_preview_fetch(
    Path((id, link_id)): Path<(Uuid, Uuid)>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    let url = match owned_link_url(&state.pool, auth.effective_user_id, id, link_id).await {
        Some(u) => u,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({"error":"link not found"})),
            )
                .into_response()
        }
    };
    match crate::preview::fetch_preview(&url, state.config.preview_allow_private).await {
        Ok(p) => {
            let _ = sqlx::query(
                r#"INSERT INTO link_previews (link_id, status, image_url, content_type, image, fetched_at)
                   VALUES ($1,'ok',$2,$3,$4,now())
                   ON CONFLICT (link_id) DO UPDATE SET status='ok', image_url=excluded.image_url,
                     content_type=excluded.content_type, image=excluded.image, fetched_at=now()"#,
            )
            .bind(link_id)
            .bind(&p.image_url)
            .bind(&p.content_type)
            .bind(&p.bytes)
            .execute(&state.pool)
            .await;
            state.metrics.inc("previews_total", &[("result", "ok")]);
            (
                StatusCode::OK,
                Json(serde_json::json!({"preview": {"available": true}})),
            )
                .into_response()
        }
        Err(reason) => {
            let _ = sqlx::query(
                r#"INSERT INTO link_previews (link_id, status, fetched_at) VALUES ($1,'none',now())
                   ON CONFLICT (link_id) DO UPDATE SET status='none', image=NULL, content_type=NULL, fetched_at=now()"#,
            )
            .bind(link_id)
            .execute(&state.pool)
            .await;
            // The reason is a short category ("blocked address", "no image"),
            // never the URL or the resolved host.
            state.metrics.inc("previews_total", &[("result", reason)]);
            (
                StatusCode::OK,
                Json(serde_json::json!({"preview": {"available": false, "reason": reason}})),
            )
                .into_response()
        }
    }
}

/// Serve the stored thumbnail from linq. No redirect to the origin, no
/// third-party request from the browser, so the CSP needs no frame/img source.
pub async fn h_link_preview_image(
    Path((id, link_id)): Path<(Uuid, Uuid)>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    let row: Option<(Vec<u8>, Option<String>)> = sqlx::query_as(
        r#"SELECT p.image, p.content_type FROM link_previews p
           JOIN item_links l ON l.id=p.link_id
           JOIN items i ON i.id=l.item_id
           WHERE p.link_id=$1 AND l.item_id=$2 AND i.owner_id=$3
             AND p.status='ok' AND p.image IS NOT NULL"#,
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
            let ct = ctype.unwrap_or_else(|| "image/png".to_string());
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
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"no preview"})),
        )
            .into_response(),
    }
}

pub async fn h_list_folders(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    let rows = crate::folders::list_folders(&state.pool, auth.effective_user_id).await;
    Json(serde_json::json!({"folders": rows}))
}

pub async fn h_create_folder(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<UpsertFolderInput>,
) -> impl IntoResponse {
    let owner = auth.effective_user_id;
    match crate::folders::create_path(
        &state.pool,
        owner,
        &input.name,
        input.parent_id,
        input.color.as_deref(),
        input.icon.as_deref(),
    )
    .await
    {
        Ok(folder) => {
            let rows = crate::folders::list_folders(&state.pool, owner).await;
            (
                StatusCode::OK,
                Json(serde_json::json!({"folder": folder, "folders": rows})),
            )
                .into_response()
        }
        Err(e) => e.into_response(),
    }
}

pub async fn h_update_folder(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<UpdateFolderInput>,
) -> impl IntoResponse {
    let owner = auth.effective_user_id;
    match crate::folders::update_folder(&state.pool, owner, id, &input).await {
        Ok(folder) => {
            let rows = crate::folders::list_folders(&state.pool, owner).await;
            (
                StatusCode::OK,
                Json(serde_json::json!({"folder": folder, "folders": rows})),
            )
                .into_response()
        }
        Err(e) => e.into_response(),
    }
}

pub async fn h_reorder_folders(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<ReorderFoldersInput>,
) -> impl IntoResponse {
    let owner = auth.effective_user_id;
    match crate::folders::reorder_folders(&state.pool, owner, input.parent_id, &input.ids).await {
        Ok(rows) => (StatusCode::OK, Json(serde_json::json!({"folders": rows}))).into_response(),
        Err(e) => e.into_response(),
    }
}

pub async fn h_delete_folder(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    let owner = auth.effective_user_id;
    match crate::folders::delete_folder(&state.pool, owner, id).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => e.into_response(),
    }
}

pub async fn set_reading_list(
    pool: &PgPool,
    owner: Uuid,
    item_ids: &[Uuid],
    enabled: bool,
) -> Result<u64, sqlx::Error> {
    if item_ids.is_empty() {
        return Ok(0);
    }
    let res = sqlx::query(
        "UPDATE items SET is_reading_list=$1, updated_at=now() WHERE owner_id=$2 AND id = ANY($3)",
    )
    .bind(enabled)
    .bind(owner)
    .bind(item_ids)
    .execute(pool)
    .await?;
    Ok(res.rows_affected())
}

pub async fn h_set_reading_list(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<ReadingListInput>,
) -> impl IntoResponse {
    match set_reading_list(
        &state.pool,
        auth.effective_user_id,
        &input.item_ids,
        input.enabled,
    )
    .await
    {
        Ok(updated) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "updated": updated})),
        )
            .into_response(),
        Err(e) => {
            tracing::error!(error = %e, "reading list update failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": "internal server error"})),
            )
                .into_response()
        }
    }
}

pub async fn h_bulk_move_items(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<MoveItemsInput>,
) -> impl IntoResponse {
    let owner = auth.effective_user_id;
    match crate::folders::move_items(&state.pool, owner, &input.item_ids, input.folder_id).await {
        Ok(moved) => (
            StatusCode::OK,
            Json(serde_json::json!({"ok": true, "moved": moved})),
        )
            .into_response(),
        Err(e) => e.into_response(),
    }
}

pub async fn h_list_tags(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    #[derive(sqlx::FromRow, serde::Serialize)]
    struct Row {
        id: Uuid,
        name: String,
        color: Option<String>,
    }
    let rows =
        sqlx::query_as::<_, Row>("SELECT id,name,color FROM tags WHERE owner_id=$1 ORDER BY name")
            .bind(auth.effective_user_id)
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default();
    Json(serde_json::json!({"tags": rows}))
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: String,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub unread: Option<bool>,
    pub archived: Option<bool>,
    pub reading_list: Option<bool>,
}
#[derive(Debug, Deserialize)]
pub struct AutocompleteQuery {
    pub kind: String,
    pub q: Option<String>,
}

/// Largest ranked window the paginated API can walk. Ten pages of 50.
pub const SEARCH_MAX_CANDIDATES: usize = 500;
/// Default page size for search results.
pub const SEARCH_DEFAULT_PAGE_SIZE: usize = 10;
/// Maximum accepted page size override for additive API compatibility.
pub const SEARCH_MAX_PAGE_SIZE: usize = 50;
/// Maximum number of results returned by the MCP tool.
pub const SEARCH_LIMIT: usize = 50;

/// Bounded search: filter in SQL, cap the candidate set, hydrate only those
/// ids, then re-rank with the same fuzzy scorer as before. The old path loaded
/// the whole library on every request, which is what saturated the pool.
/// Returns the ranked hits and whether the candidate window was truncated.
pub async fn search_candidates(
    pool: &PgPool,
    owner_id: Uuid,
    query: &str,
    max: i64,
    read_filter: ReadFilter,
) -> (Vec<(f64, Item)>, bool) {
    let archived = read_filter.archived_only();
    let unread_filter = read_filter.unread;
    let q = query.trim().to_lowercase();
    if q.is_empty() || max <= 0 {
        return (Vec::new(), false);
    }
    let mut tokens = tokenize(&q);
    tokens.truncate(6);
    if tokens.is_empty() {
        tokens.push(q.clone());
    }
    let patterns: Vec<String> = tokens.iter().map(|t| like_contains(t)).collect();
    // Three set-based branches instead of one correlated predicate: each table
    // is scanned once, so the cost does not multiply by the library size.
    // Fuzzy comparison is capped at the first 200 chars of long fields: ILIKE
    // still covers the whole value, and this keeps trigram work bounded.
    let ids = sqlx::query_scalar::<_, Uuid>(
        r#"
        WITH matches AS (
            SELECT i.id
            FROM items i
            LEFT JOIN folders f ON f.id = i.folder_id
            WHERE i.owner_id = $1
              AND (
                i.title ILIKE ANY($2)
                OR coalesce(i.description, '') ILIKE ANY($2)
                OR coalesce(f.name, '') ILIKE ANY($2)
                OR EXISTS (
                  SELECT 1 FROM unnest($5::text[]) AS tok
                  WHERE similarity(i.title, tok) >= 0.3
                     OR word_similarity(tok, left(coalesce(i.description, ''), 200)) >= 0.5
                     OR similarity(coalesce(f.name, ''), tok) >= 0.3
                )
              )
            UNION
            SELECT it.item_id
            FROM item_tags it
            JOIN tags t ON t.id = it.tag_id
            JOIN items i ON i.id = it.item_id
            WHERE i.owner_id = $1
              AND (
                t.name ILIKE ANY($2)
                OR EXISTS (
                  SELECT 1 FROM unnest($5::text[]) AS tok
                  WHERE similarity(t.name, tok) >= 0.3
                )
              )
            UNION
            SELECT l.item_id
            FROM item_links l
            JOIN items i ON i.id = l.item_id
            WHERE i.owner_id = $1
              AND (
                l.url ILIKE ANY($2)
                OR coalesce(l.label, '') ILIKE ANY($2)
                OR l.tags_text ILIKE ANY($2)
                OR EXISTS (
                  SELECT 1 FROM unnest($5::text[]) AS tok
                  WHERE word_similarity(tok, left(l.url, 200)) >= 0.5
                     OR word_similarity(tok, left(l.tags_text, 200)) >= 0.5
                     OR word_similarity(tok, left(coalesce(l.label, ''), 100)) >= 0.5
                )
              )
        )
        SELECT i.id
        FROM items i
        JOIN matches m ON m.id = i.id
        LEFT JOIN folders f ON f.id = i.folder_id
        WHERE i.owner_id = $1
          AND ($6::bool IS NULL OR i.is_unread=$6)
          AND i.is_archived=$7
          AND ($8::bool IS NULL OR i.is_reading_list=$8)
        ORDER BY GREATEST(
          similarity(i.title, $3),
          similarity(left(coalesce(i.description, ''), 200), $3),
          similarity(coalesce(f.name, ''), $3)
        ) DESC, i.is_favorite DESC, i.updated_at DESC
        LIMIT $4
    "#,
    )
    .bind(owner_id)
    .bind(patterns.as_slice())
    .bind(&q)
    .bind(max)
    .bind(tokens.as_slice())
    .bind(unread_filter)
    .bind(archived)
    .bind(read_filter.reading_list)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let capped = ids.len() as i64 >= max;
    let items = load_items_by_ids(pool, owner_id, &ids).await;
    let mut scored: Vec<(f64, Item)> = items
        .into_iter()
        .map(|item| (score_item(&q, &item), item))
        .filter(|(s, _)| *s >= 0.55)
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    (scored, capped)
}

/// Bounds for one page of ranked results. Pure so the page contract is
/// testable without a database.
pub fn page_bounds(total: usize, page: usize, page_size: usize) -> (usize, usize) {
    let start = page.saturating_sub(1).saturating_mul(page_size).min(total);
    let end = start.saturating_add(page_size).min(total);
    (start, end)
}

/// One page of ranked hits, the number of ranked hits available, and whether
/// the candidate window itself was truncated.
pub async fn search_page(
    pool: &PgPool,
    owner_id: Uuid,
    query: &str,
    page: usize,
    page_size: usize,
    read_filter: ReadFilter,
) -> (Vec<(f64, Item)>, usize, bool) {
    let (ranked, capped) = search_candidates(
        pool,
        owner_id,
        query,
        SEARCH_MAX_CANDIDATES as i64,
        read_filter,
    )
    .await;
    let total = ranked.len();
    let (start, end) = page_bounds(total, page, page_size);
    (ranked[start..end].to_vec(), total, capped)
}

pub async fn h_search(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Query(q): Query<SearchQuery>,
) -> impl IntoResponse {
    let qv = q.q.trim().to_string();
    if qv.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": "q is required"})),
        )
            .into_response();
    }
    let page = q.page.unwrap_or(1) as usize;
    let page_size = (q.page_size.unwrap_or(SEARCH_DEFAULT_PAGE_SIZE as u32) as usize)
        .clamp(1, SEARCH_MAX_PAGE_SIZE);
    if page == 0 || (page - 1).saturating_mul(page_size) >= SEARCH_MAX_CANDIDATES {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "page out of range",
                "max_page": SEARCH_MAX_CANDIDATES / page_size,
            })),
        )
            .into_response();
    }
    state.metrics.inc1("searches_total");
    let (scored, total, capped) = search_page(
        &state.pool,
        auth.effective_user_id,
        &qv,
        page,
        page_size,
        ReadFilter::new(q.unread, q.archived, q.reading_list),
    )
    .await;
    let results: Vec<serde_json::Value> = scored
        .into_iter()
        .map(|(s, item)| serde_json::json!({"score": s, "item": item}))
        .collect();
    let count = results.len();
    let has_more = page.saturating_mul(page_size) < total;
    (
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(serde_json::json!({
            "query": qv,
            "page": page,
            "page_size": page_size,
            "total": total,
            "total_capped": capped,
            "count": count,
            "has_more": has_more,
            "items": results,
        })),
    )
        .into_response()
}

/// Literal substring pattern for ILIKE. User input is never treated as a
/// wildcard, and the pattern is trgm-index friendly.
fn like_contains(q: &str) -> String {
    let escaped = q
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{}%", escaped)
}

pub async fn h_autocomplete(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Query(q): Query<AutocompleteQuery>,
) -> impl IntoResponse {
    let ql = q.q.unwrap_or_default().trim().to_lowercase();
    let pattern = like_contains(&ql);
    let owner = auth.effective_user_id;
    // One query per request, whatever the library size: SELECT DISTINCT over the
    // owning table with a trgm-backed substring match plus similarity for typos.
    let sql = match q.kind.as_str() {
        "tag" => {
            r#"
            SELECT name FROM (
              SELECT DISTINCT name FROM tags WHERE owner_id=$1
              UNION
              SELECT DISTINCT unnest(l.tags) AS name FROM item_links l
                JOIN items i ON i.id=l.item_id WHERE i.owner_id=$1
            ) s
            WHERE $2='' OR name ILIKE $3 ESCAPE '\' OR similarity(name,$2) > 0.3
            ORDER BY name LIMIT 10
        "#
        }
        "folder" => {
            r#"
            SELECT name FROM folders WHERE owner_id=$1
              AND ($2='' OR name ILIKE $3 ESCAPE '\' OR similarity(name,$2) > 0.3)
            ORDER BY name LIMIT 10
        "#
        }
        "url" => {
            r#"
            SELECT DISTINCT l.url FROM item_links l JOIN items i ON i.id=l.item_id
            WHERE i.owner_id=$1
              AND ($2='' OR l.url ILIKE $3 ESCAPE '\' OR similarity(l.url,$2) > 0.5)
            ORDER BY 1 LIMIT 10
        "#
        }
        // "title", "item" and anything else: item titles.
        _ => {
            r#"
            SELECT title FROM items WHERE owner_id=$1
              AND ($2='' OR title ILIKE $3 ESCAPE '\' OR similarity(title,$2) > 0.55)
            ORDER BY title LIMIT 10
        "#
        }
    };
    let suggestions: Vec<String> = sqlx::query_scalar::<_, String>(sql)
        .bind(owner)
        .bind(&ql)
        .bind(&pattern)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    Json(serde_json::json!({"suggestions": suggestions}))
}

#[derive(Debug, Deserialize)]
pub struct LinkTitleQuery {
    pub url: String,
}

/// Best-effort page title for the add-link UI. Uses the same guarded,
/// SSRF-safe fetch path as previews and never logs the URL or response.
pub async fn h_link_title(
    State(state): State<AppState>,
    Extension(_auth): Extension<AuthUser>,
    Query(q): Query<LinkTitleQuery>,
) -> impl IntoResponse {
    let url = normalize_url(&q.url);
    if url.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": "url required"})),
        )
            .into_response();
    }
    match crate::preview::fetch_page_title(&url, state.config.preview_allow_private).await {
        Ok(title) => Json(serde_json::json!({"title": title})).into_response(),
        Err(_) => Json(serde_json::json!({"title": null})).into_response(),
    }
}

/// Mint a stateless Safari extension bearer token for the signed-in user.
/// Only the browser session (cookie) may call this, so an extension token
/// cannot mint another one. Tokens are owned by the authenticated account,
/// never an impersonated user.
pub async fn h_extension_connect(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    if auth.via != "cookie" && auth.via != "dev" {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error": "browser login required"})),
        )
            .into_response();
    }
    let owner = auth.user_id;
    let issued =
        crate::auth::issue_extension_token(&state.config, owner, &auth.oidc_sub, &auth.email);
    let expires_at = time::OffsetDateTime::from_unix_timestamp(issued.expires_at)
        .ok()
        .and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_default();
    let mut resp = Json(serde_json::json!({
        "token": issued.token,
        "expires_at": expires_at,
        "user": {
            "id": owner,
            "email": auth.email,
            "display_name": auth.display_name,
        },
    }))
    .into_response();
    resp.headers_mut()
        .insert("Cache-Control", HeaderValue::from_static("no-store"));
    resp
}

pub async fn h_me(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        email: String,
        display_name: Option<String>,
        avatar_url: Option<String>,
        is_admin: bool,
        mark_read_on_open: bool,
    }
    let u = sqlx::query_as::<_, Row>(
        "SELECT id, email, display_name, avatar_url, is_admin, mark_read_on_open FROM users WHERE id=$1",
    )
    .bind(auth.effective_user_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let imp_enabled = state.config.impersonation_enabled;
    let (id, email, name, avatar, is_admin, can_imp, mark_read) = match u {
        Some(r) => {
            let adm = auth.is_admin || r.is_admin;
            (
                r.id.to_string(),
                r.email,
                r.display_name,
                r.avatar_url,
                adm,
                adm && imp_enabled,
                r.mark_read_on_open,
            )
        }
        None => (
            auth.effective_user_id.to_string(),
            auth.email.clone(),
            auth.display_name.clone(),
            None,
            auth.is_admin,
            auth.is_admin && imp_enabled,
            true,
        ),
    };
    Json(
        serde_json::json!({"user": {"id": id, "sub": auth.oidc_sub, "effective_id": auth.effective_user_id.to_string(), "email": email, "display_name": name, "avatar_url": avatar, "is_admin": is_admin, "can_impersonate": can_imp, "impersonating": auth.impersonating, "via": auth.via, "settings": {"mark_read_on_open": mark_read}}}),
    )
}

pub async fn h_update_me(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<UpdateMeInput>,
) -> impl IntoResponse {
    if let Some(mark) = input.mark_read_on_open {
        let _ = sqlx::query("UPDATE users SET mark_read_on_open=$1, updated_at=now() WHERE id=$2")
            .bind(mark)
            .bind(auth.effective_user_id)
            .execute(&state.pool)
            .await;
    }
    h_me(State(state), Extension(auth)).await
}

pub async fn h_stats(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    let c_items: i64 = sqlx::query_scalar("SELECT count(*) FROM items WHERE owner_id=$1")
        .bind(auth.effective_user_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten()
        .unwrap_or(0);
    let c_links: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM item_links l JOIN items i ON i.id=l.item_id WHERE i.owner_id=$1",
    )
    .bind(auth.effective_user_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten()
    .unwrap_or(0);
    let c_folders: i64 = sqlx::query_scalar("SELECT count(*) FROM folders WHERE owner_id=$1")
        .bind(auth.effective_user_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten()
        .unwrap_or(0);
    let c_tags: i64 = sqlx::query_scalar("SELECT count(*) FROM tags WHERE owner_id=$1")
        .bind(auth.effective_user_id)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten()
        .unwrap_or(0);
    Json(
        serde_json::json!({"items": c_items, "links": c_links, "folders": c_folders, "tags": c_tags}),
    )
}

/// Running build, for the UI footer. Additive: version always present, sha optional.
pub async fn h_version() -> impl IntoResponse {
    let mut body = serde_json::json!({
        "version": crate::metrics::version(),
        "repo": "https://github.com/aseemsavio/linq",
    });
    if let Some(sha) = crate::metrics::GIT_SHA {
        body["git_sha"] = serde_json::json!(sha);
    }
    Json(body)
}

#[derive(Debug, Deserialize)]
pub struct UsersQuery {
    pub q: Option<String>,
}

pub async fn h_users(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Query(q): Query<UsersQuery>,
) -> impl IntoResponse {
    if !auth.is_admin && !auth.can_impersonate {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error":"admin only"})),
        )
            .into_response();
    }
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        oidc_sub: String,
        email: String,
        display_name: Option<String>,
        avatar_url: Option<String>,
        is_admin: bool,
        created_at: time::OffsetDateTime,
        last_seen_at: Option<time::OffsetDateTime>,
        item_count: i64,
        link_count: i64,
    }
    fn ts(v: time::OffsetDateTime) -> String {
        v.format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default()
    }
    let term = q.q.unwrap_or_default().trim().to_string();
    let like = format!("%{}%", term);
    let rows = sqlx::query_as::<_, Row>(
        r#"SELECT u.id, u.oidc_sub, u.email, u.display_name, u.avatar_url,
                  u.is_admin, u.created_at, u.last_seen_at,
                  (SELECT count(*) FROM items i WHERE i.owner_id=u.id)::bigint AS item_count,
                  (SELECT count(*) FROM item_links l JOIN items i ON i.id=l.item_id WHERE i.owner_id=u.id)::bigint AS link_count
           FROM users u
           WHERE u.oidc_sub <> 'dev-user'
             AND ($1 = '' OR u.email ILIKE $2 OR coalesce(u.display_name,'') ILIKE $2)
           ORDER BY u.is_admin DESC, u.email LIMIT 200"#,
    )
    .bind(&term)
    .bind(&like)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let users: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|r| {
            serde_json::json!({
                "id": r.id,
                "oidc_sub": r.oidc_sub,
                "email": r.email,
                "display_name": r.display_name,
                "avatar_url": r.avatar_url,
                "is_admin": r.is_admin,
                "can_impersonate": r.is_admin && state.config.impersonation_enabled,
                "created_at": ts(r.created_at),
                "last_seen_at": r.last_seen_at.map(ts),
                "item_count": r.item_count,
                "link_count": r.link_count,
            })
        })
        .collect();
    Json(serde_json::json!({"users": users})).into_response()
}

pub async fn h_create_tag(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<UpsertTagInput>,
) -> impl IntoResponse {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"name required"})),
        )
            .into_response();
    }
    let existing: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM tags WHERE owner_id=$1 AND name=$2")
            .bind(auth.effective_user_id)
            .bind(&name)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let created = existing.is_none();
    if created {
        let _ = ensure_tag(&state.pool, auth.effective_user_id, &name).await;
    }
    #[derive(sqlx::FromRow, serde::Serialize)]
    struct Row {
        id: Uuid,
        name: String,
        color: Option<String>,
    }
    let rows =
        sqlx::query_as::<_, Row>("SELECT id,name,color FROM tags WHERE owner_id=$1 ORDER BY name")
            .bind(auth.effective_user_id)
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default();
    (
        StatusCode::OK,
        Json(serde_json::json!({"tags": rows, "created": created})),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub struct RecentInput {
    pub item_id: Uuid,
    pub link_id: Uuid,
}

pub async fn h_record_recent(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
    Json(input): Json<RecentInput>,
) -> impl IntoResponse {
    let link: Option<Uuid> = sqlx::query_scalar(
        "SELECT l.id FROM item_links l JOIN items i ON i.id=l.item_id WHERE l.id=$1 AND l.item_id=$2 AND i.owner_id=$3"
    ).bind(input.link_id).bind(input.item_id).bind(auth.effective_user_id).fetch_optional(&state.pool).await.ok().flatten();
    if link.is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error":"link not found"})),
        )
            .into_response();
    }
    let _ = sqlx::query(
        r#"INSERT INTO recent_links (user_id, item_id, link_id, accessed_at, access_count) VALUES ($1,$2,$3,now(),1)
           ON CONFLICT (user_id, link_id) DO UPDATE SET accessed_at=now(), item_id=excluded.item_id, access_count=recent_links.access_count+1"#
    ).bind(auth.effective_user_id).bind(input.item_id).bind(input.link_id).execute(&state.pool).await;
    state.metrics.inc1("recent_records_total");
    (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response()
}

pub async fn h_recent(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthUser>,
) -> impl IntoResponse {
    #[derive(sqlx::FromRow)]
    struct Row {
        item_id: Uuid,
        link_id: Uuid,
        access_count: i32,
    }
    let frequent_rows = sqlx::query_as::<_, Row>(
        r#"SELECT r.item_id, r.link_id, r.access_count FROM recent_links r
           JOIN items i ON i.id=r.item_id
           WHERE r.user_id=$1 ORDER BY r.access_count DESC, r.accessed_at DESC LIMIT 60"#,
    )
    .bind(auth.effective_user_id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let recent_rows = sqlx::query_as::<_, Row>(
        r#"SELECT r.item_id, r.link_id, r.access_count FROM recent_links r
           JOIN items i ON i.id=r.item_id
           WHERE r.user_id=$1 ORDER BY r.accessed_at DESC LIMIT 60"#,
    )
    .bind(auth.effective_user_id)
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();

    let mut frequent_items = std::collections::HashSet::new();
    let mut frequent = Vec::new();
    for r in frequent_rows {
        if !frequent_items.insert(r.item_id) {
            continue;
        }
        if let Some(item) = fetch_item(&state.pool, auth.effective_user_id, r.item_id).await {
            frequent.push(serde_json::json!({"item": item, "link_id": r.link_id, "access_count": r.access_count}));
        }
        if frequent.len() >= 3 {
            break;
        }
    }

    let mut recent_items = std::collections::HashSet::new();
    let mut recent = Vec::new();
    for r in recent_rows {
        if frequent_items.contains(&r.item_id) {
            continue;
        }
        if !recent_items.insert(r.item_id) {
            continue;
        }
        if let Some(item) = fetch_item(&state.pool, auth.effective_user_id, r.item_id).await {
            recent.push(serde_json::json!({"item": item, "link_id": r.link_id, "access_count": r.access_count}));
        }
        if recent.len() >= 2 {
            break;
        }
    }

    let count = frequent.len() + recent.len();
    Json(serde_json::json!({"frequent": frequent, "recent": recent, "count": count}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn url_normalization_rules() {
        assert_eq!(
            normalize_url("192.168.1.10:8080/ui"),
            "http://192.168.1.10:8080/ui"
        );
        assert_eq!(normalize_url("10.0.0.1"), "http://10.0.0.1");
        assert_eq!(
            normalize_url("localhost:3000/app"),
            "http://localhost:3000/app"
        );
        assert_eq!(normalize_url("[::1]:8080"), "http://[::1]:8080");
        assert_eq!(
            normalize_url("plex.example.com"),
            "https://plex.example.com"
        );
        assert_eq!(
            normalize_url("example.com/path?q=1"),
            "https://example.com/path?q=1"
        );
        assert_eq!(
            normalize_url("https://already.example.com/x"),
            "https://already.example.com/x"
        );
        assert_eq!(
            normalize_url("http://192.168.1.5:9000"),
            "http://192.168.1.5:9000"
        );
        assert_eq!(normalize_url("  example.com  "), "https://example.com");
        assert_eq!(normalize_url(""), "");
        assert_eq!(
            normalize_url("//nas.local/archive"),
            "https://nas.local/archive"
        );
    }
    #[test]
    fn fuzzy_typos_across_fields() {
        // title typo
        assert!(fuzzy_score("ples", "Plex") >= 0.55 || fuzzy_score("plex", "Ples") >= 0.55);
        assert!(fuzzy_score("yotube", "youtube") >= 0.55);
        assert!(fuzzy_score("grafana", "Grafana dashboards") >= 0.9);
        // token landing in different field text (caller concatenates fields, mirroring search)
        let hay = "Plex Media Server movies https://htpc.local plex-vpn Tailscale";
        assert!(fuzzy_score("plex tailscale", hay) >= 0.55);
        assert!(fuzzy_score("notarealhost", "host") < 0.55);
        assert!(fuzzy_score("", "anything") == 0.0);
    }
    #[test]
    fn multi_word_or_semantics() {
        // One query term in the title, the other in a link tag: both exist.
        let scoolinary =
            "Neapolitan Pizza https://scoolinary.com/courses/neapolitan-pizza Course food";
        assert!(fuzzy_score("pizza course", scoolinary) >= 0.55);
        // One junk term must not hide the real one.
        assert!(fuzzy_score("zzzz pizza", "Neapolitan Pizza") >= 0.55);
        // Typo tolerance is per token.
        assert!(fuzzy_score("grafan monitorng", "Grafana (observability)") >= 0.55);
        // Coverage wins, and exact beats fuzzy.
        let both = fuzzy_score("pizza course", scoolinary);
        let one = fuzzy_score("pizza course", "Neapolitan Pizza");
        assert!(both > one);
        let exact = fuzzy_score("grafana dashboards", "Grafana dashboards");
        let fuzzy = fuzzy_score("grafana dashbords", "Grafana dashboards");
        assert!(exact > fuzzy);
        // Junk alone still returns nothing.
        assert!(fuzzy_score("zzzz qqqq", "Neapolitan Pizza") < 0.55);
        // Single-word scoring is untouched.
        assert_eq!(fuzzy_score("pizza", "Neapolitan Pizza"), 1.0);
    }
    #[test]
    fn detect_type_rules() {
        assert_eq!(detect_type("https://plex.example.com"), "app");
        assert_eq!(detect_type("https://example.com/one"), "app");
        assert_eq!(detect_type("https://example.com/a/b"), "link");
    }
    #[test]
    fn icon_guess() {
        assert_eq!(guess_icon("https://plex.example.com", ""), "play");
        assert_eq!(guess_icon("https://example.com", "YouTube"), "youtube");
    }
    #[test]
    fn page_bounds_walks_ranked_results() {
        assert_eq!(page_bounds(120, 1, 50), (0, 50));
        assert_eq!(page_bounds(120, 2, 50), (50, 100));
        assert_eq!(page_bounds(120, 3, 50), (100, 120));
        assert_eq!(page_bounds(120, 4, 50), (120, 120));
        assert_eq!(page_bounds(0, 1, 50), (0, 0));
        assert_eq!(page_bounds(120, 0, 50), (0, 50));
    }
    #[test]
    fn clip_respects_utf8() {
        assert_eq!(clip("héllo", 2), "hé");
        assert_eq!(clip("abc", 10), "abc");
    }
    #[test]
    fn like_pattern_escapes_wildcards() {
        // User input must never become a SQL wildcard, and the trigram index
        // expects the escaped form.
        assert_eq!(like_contains("50%_off"), "%50\\%\\_off%");
        assert_eq!(like_contains("a\\b"), "%a\\\\b%");
    }
}
