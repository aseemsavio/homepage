use crate::api::*;
use crate::auth::AppState;
use crate::models::*;
use axum::{extract::State, http::StatusCode, response::IntoResponse, Extension, Json};
use serde_json::{json, Value};
use uuid::Uuid;

pub fn tool_list() -> Value {
    let tools = vec![
        (
            "list_items",
            "List linq items with optional filters",
            json!({"type":"object","properties":{"type":{"type":"string","enum":["app","link","note","bookmark","service"]},"folder":{"type":"string"},"tag":{"type":"string"},"favorite":{"type":"boolean"},"unread":{"type":"boolean"},"archived":{"type":"boolean"},"reading_list":{"type":"boolean"}},"additionalProperties":false}),
        ),
        (
            "search_items",
            "Typo-tolerant search over titles, links, descriptions, tags",
            json!({"type":"object","properties":{"q":{"type":"string"},"unread":{"type":"boolean"},"archived":{"type":"boolean"},"reading_list":{"type":"boolean"}},"required":["q"],"additionalProperties":false}),
        ),
        (
            "get_item",
            "Get a single item by id",
            json!({"type":"object","properties":{"id":{"type":"string"}},"required":["id"],"additionalProperties":false}),
        ),
        (
            "create_item",
            "Create an item with title and links",
            json!({"type":"object","properties":{"title":{"type":"string"},"description":{"type":"string"},"icon":{"type":"string"},"type":{"type":"string"},"color":{"type":"string"},"folder":{"type":"string"},"is_unread":{"type":"boolean"},"is_archived":{"type":"boolean"},"is_reading_list":{"type":"boolean"},"tags":{"type":"array","items":{"type":"string"}},"links":{"type":"array","items":{"type":"object","properties":{"url":{"type":"string"},"label":{"type":"string"},"icon":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}}},"required":["url"]}}},"required":["title"],"additionalProperties":false}),
        ),
        (
            "quick_create",
            "Create from a single URL (auto title/type/icon)",
            json!({"type":"object","properties":{"url":{"type":"string"},"title":{"type":"string"},"description":{"type":"string"},"icon":{"type":"string"},"folder":{"type":"string"},"is_unread":{"type":"boolean"},"is_archived":{"type":"boolean"},"tags":{"type":"array","items":{"type":"string"}},"link_label":{"type":"string"},"link_icon":{"type":"string"},"link_tags":{"type":"array","items":{"type":"string"}}},"required":["url"],"additionalProperties":false}),
        ),
        (
            "update_item",
            "Update an item",
            json!({"type":"object","properties":{"id":{"type":"string"},"title":{"type":"string"},"description":{"type":"string"},"icon":{"type":"string"},"type":{"type":"string"},"color":{"type":"string"},"folder":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}},"is_favorite":{"type":"boolean"},"is_unread":{"type":"boolean"},"is_archived":{"type":"boolean"},"is_reading_list":{"type":"boolean"}},"required":["id"],"additionalProperties":false}),
        ),
        (
            "delete_item",
            "Delete an item",
            json!({"type":"object","properties":{"id":{"type":"string"}},"required":["id"],"additionalProperties":false}),
        ),
        (
            "add_link",
            "Add a link (e.g. tailscale/vpn/public) to an item",
            json!({"type":"object","properties":{"id":{"type":"string"},"url":{"type":"string"},"label":{"type":"string"},"icon":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}}},"required":["id","url"],"additionalProperties":false}),
        ),
        (
            "list_folders",
            "List folders",
            json!({"type":"object","properties":{},"additionalProperties":false}),
        ),
        (
            "create_folder",
            "Create a folder; name may be a path like a/b/c to create nested folders",
            json!({"type":"object","properties":{"name":{"type":"string"},"color":{"type":"string"},"icon":{"type":"string"},"parent_id":{"type":"string"}},"required":["name"],"additionalProperties":false}),
        ),
        (
            "update_folder",
            "Rename, move, pin or restyle a folder",
            json!({"type":"object","properties":{"id":{"type":"string"},"name":{"type":"string"},"color":{"type":"string"},"icon":{"type":"string"},"parent_id":{"type":["string","null"]},"is_pinned":{"type":"boolean"}},"required":["id"],"additionalProperties":false}),
        ),
        (
            "reorder_folders",
            "Set the sibling order for folders under a parent (or root)",
            json!({"type":"object","properties":{"parent_id":{"type":["string","null"]},"ids":{"type":"array","items":{"type":"string"}}},"required":["ids"],"additionalProperties":false}),
        ),
        (
            "move_items",
            "Move one or more items to a folder (Home when folder_id is omitted)",
            json!({"type":"object","properties":{"item_ids":{"type":"array","items":{"type":"string"}},"folder_id":{"type":"string"}},"required":["item_ids"],"additionalProperties":false}),
        ),
        (
            "list_reading_list",
            "List items saved in the reading list",
            json!({"type":"object","properties":{"archived":{"type":"boolean"}},"additionalProperties":false}),
        ),
        (
            "add_to_reading_list",
            "Add items to the saved reading list",
            json!({"type":"object","properties":{"item_ids":{"type":"array","items":{"type":"string"}}},"required":["item_ids"],"additionalProperties":false}),
        ),
        (
            "remove_from_reading_list",
            "Remove items from the saved reading list",
            json!({"type":"object","properties":{"item_ids":{"type":"array","items":{"type":"string"}}},"required":["item_ids"],"additionalProperties":false}),
        ),
        (
            "list_tags",
            "List tags",
            json!({"type":"object","properties":{},"additionalProperties":false}),
        ),
        (
            "get_stats",
            "linq statistics",
            json!({"type":"object","properties":{},"additionalProperties":false}),
        ),
    ];
    json!(tools
        .into_iter()
        .map(
            |(name, desc, schema)| json!({"name": name, "description": desc, "inputSchema": schema})
        )
        .collect::<Vec<_>>())
}

pub async fn handle_mcp(
    State(state): State<AppState>,
    Extension(auth): Extension<crate::auth::AuthUser>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let method = body
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("unknown");
    let id_val = body.get("id").cloned().unwrap_or(Value::Null);
    let params = body.get("params").cloned().unwrap_or(json!({}));
    match method {
        "initialize" => {
            let result = json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "linq", "version": crate::metrics::version()}
            });
            (
                StatusCode::OK,
                Json(json!({"jsonrpc":"2.0","id":id_val,"result":result})),
            )
                .into_response()
        }
        "ping" => (
            StatusCode::OK,
            Json(json!({"jsonrpc":"2.0","id":id_val,"result":{}})),
        )
            .into_response(),
        "tools/list" => (
            StatusCode::OK,
            Json(json!({"jsonrpc":"2.0","id":id_val,"result":{"tools": tool_list()}})),
        )
            .into_response(),
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let out = call_tool(&state, auth, name, &args).await;
            let status = if out.get("isError").and_then(|v| v.as_bool()) == Some(true) {
                "error"
            } else {
                "ok"
            };
            state.metrics.inc(
                "mcp_tool_calls_total",
                &[("tool", name), ("status", status)],
            );
            if name == "search_items" {
                state.metrics.inc1("searches_total");
            }
            (
                StatusCode::OK,
                Json(json!({"jsonrpc":"2.0","id":id_val,"result": out})),
            )
                .into_response()
        }
        "notifications/initialized" | "notifications/cancelled" | "notifications/progress" => {
            (StatusCode::NO_CONTENT, "").into_response()
        }
        _ => {
            if id_val.is_null() {
                (StatusCode::NO_CONTENT, "").into_response()
            } else {
                (StatusCode::OK, Json(json!({"jsonrpc":"2.0","id":id_val,"error":{"code":-32601,"message":format!("method not found: {}", method)}}))).into_response()
            }
        }
    }
}

async fn call_tool(
    state: &AppState,
    auth: crate::auth::AuthUser,
    name: &str,
    args: &Value,
) -> Value {
    let owner = auth.effective_user_id;
    let pool = &state.pool;
    match name {
        "list_items" => {
            let type_ = args
                .get("type")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let tag = args
                .get("tag")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let fav = args
                .get("favorite")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let folder = args
                .get("folder")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok());
            let unread = args.get("unread").and_then(|v| v.as_bool());
            let archived = args.get("archived").and_then(|v| v.as_bool());
            let reading_list = args.get("reading_list").and_then(|v| v.as_bool());
            let items = list_items(
                pool,
                owner,
                folder,
                type_,
                tag,
                fav,
                ReadFilter::new(unread, archived, reading_list),
            )
            .await;
            json!({"content":[{"type":"text","text": serde_json::to_string_pretty(&items).unwrap()}], "structuredContent": {"items": items}})
        }
        "search_items" => {
            let qv = args
                .get("q")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let unread = args.get("unread").and_then(|v| v.as_bool());
            let archived = args.get("archived").and_then(|v| v.as_bool());
            let reading_list = args.get("reading_list").and_then(|v| v.as_bool());
            let results: Vec<Value> = search_candidates(
                pool,
                owner,
                &qv,
                SEARCH_LIMIT as i64,
                ReadFilter::new(unread, archived, reading_list),
            )
            .await
            .0
            .into_iter()
            .map(|(s, item)| json!({"score": s, "item": item}))
            .collect();
            json!({"content":[{"type":"text","text": serde_json::to_string_pretty(&results).unwrap()}], "structuredContent": {"results": results}})
        }
        "get_item" => {
            let id = match args
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok())
            {
                Some(x) => x,
                None => return err("id required"),
            };
            match fetch_item(pool, owner, id).await {
                Some(item) => {
                    json!({"content":[{"type":"text","text": serde_json::to_string_pretty(&item).unwrap()}], "structuredContent": {"item": item}})
                }
                None => err("not found"),
            }
        }
        "create_item" => {
            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if title.is_empty() {
                return err("title required");
            }
            let links: Vec<CreateLinkInput> =
                serde_json::from_value(args.get("links").cloned().unwrap_or(json!([])))
                    .unwrap_or_default();
            let folder_name = args
                .get("folder")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            // sync create (simplified inline, reuse logic by direct DB)
            let url0 = links.first().map(|l| l.url.clone()).unwrap_or_default();
            let type_ = args
                .get("type")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    if !url0.is_empty() {
                        detect_type(&url0)
                    } else {
                        "app".into()
                    }
                });
            let icon = args
                .get("icon")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    if !url0.is_empty() {
                        guess_icon(&url0, &title)
                    } else {
                        "globe".into()
                    }
                });
            let folder_id = if let Some(f) = folder_name {
                ensure_folder(pool, owner, &f).await
            } else {
                crate::auth::default_folder_id(pool, owner).await
            };
            let id = Uuid::new_v4();
            let is_unread = args
                .get("is_unread")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let is_archived = args
                .get("is_archived")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let _ = sqlx::query("INSERT INTO items (id, owner_id, folder_id, title, description, icon, color, type, is_unread, is_archived) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)").bind(id).bind(owner).bind(folder_id).bind(&title).bind(args.get("description").and_then(|v| v.as_str())).bind(&icon).bind(args.get("color").and_then(|v| v.as_str()).unwrap_or("#0a0a0a")).bind(&type_).bind(is_unread).bind(is_archived).execute(pool).await;
            if let Some(tags) = args.get("tags").and_then(|v| v.as_array()) {
                for t in tags {
                    if let Some(n) = t.as_str() {
                        if let Some(tid) = ensure_tag(pool, owner, n).await {
                            let _ = sqlx::query("INSERT INTO item_tags (item_id, tag_id) VALUES ($1,$2) ON CONFLICT DO NOTHING").bind(id).bind(tid).execute(pool).await;
                        }
                    }
                }
            }
            for (idx, l) in links.iter().enumerate() {
                let url = normalize_url(&l.url);
                if url.is_empty() {
                    continue;
                }
                let tags = norm_tags(l.tags.clone());
                let _ = sqlx::query("INSERT INTO item_links (id, item_id, url, label, icon, tags, tags_text, sort_order) VALUES (gen_random_uuid(),$1,$2,$3,$4,$5,$6,$7) ON CONFLICT (item_id, url) DO NOTHING").bind(id).bind(&url).bind(l.label.as_deref()).bind(l.icon.as_deref()).bind(&tags).bind(tags.join(" ")).bind(idx as i32).execute(pool).await;
            }
            state.metrics.inc1("items_created_total");
            match fetch_item(pool, owner, id).await {
                Some(item) => {
                    json!({"content":[{"type":"text","text": serde_json::to_string_pretty(&item).unwrap()}], "structuredContent": {"item": item}})
                }
                None => err("create failed"),
            }
        }
        "quick_create" => {
            let url = normalize_url(args.get("url").and_then(|v| v.as_str()).unwrap_or(""));
            if url.is_empty() {
                return err("url required");
            }
            // reuse create_item path via direct call with synthesized args
            let mut new_args = args.clone();
            let missing_title = new_args
                .get("title")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().is_empty())
                .unwrap_or(true);
            if missing_title {
                let host = if let Ok(u) = url::Url::parse(&url) {
                    u.host_str()
                        .map(|h| h.trim_start_matches("www.").to_string())
                        .unwrap_or(url.clone())
                } else {
                    url.clone()
                };
                let title = match tokio::time::timeout(
                    std::time::Duration::from_secs(4),
                    crate::preview::fetch_page_title(&url, state.config.preview_allow_private),
                )
                .await
                {
                    Ok(Ok(t)) => t,
                    _ => host,
                };
                new_args["title"] = json!(title);
            }
            // ensure links
            let links = json!([{"url": url, "label": new_args.get("link_label"), "icon": new_args.get("link_icon"), "tags": new_args.get("link_tags").cloned().unwrap_or(json!([]))}]);
            new_args["links"] = links;
            Box::pin(call_tool(state, auth, "create_item", &new_args)).await
        }
        "update_item" => {
            let id = match args
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok())
            {
                Some(x) => x,
                None => return err("id required"),
            };
            let ex = match fetch_item(pool, owner, id).await {
                Some(x) => x,
                None => return err("not found"),
            };
            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or(ex.title);
            let desc = args
                .get("description")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or(ex.description);
            let icon = args
                .get("icon")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or(ex.icon);
            let type_ = args
                .get("type")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or(ex.type_);
            let color = args
                .get("color")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or(ex.color);
            let is_fav = args
                .get("is_favorite")
                .and_then(|v| v.as_bool())
                .unwrap_or(ex.is_favorite);
            let folder_id = if let Some(f) = args.get("folder").and_then(|v| v.as_str()) {
                ensure_folder(pool, owner, f).await.or(ex.folder_id)
            } else {
                ex.folder_id
            };
            let is_unread = args
                .get("is_unread")
                .and_then(|v| v.as_bool())
                .unwrap_or(ex.is_unread);
            let is_archived = args
                .get("is_archived")
                .and_then(|v| v.as_bool())
                .unwrap_or(ex.is_archived);
            let is_reading_list = args
                .get("is_reading_list")
                .and_then(|v| v.as_bool())
                .unwrap_or(ex.is_reading_list);
            let _ = sqlx::query("UPDATE items SET title=$1, description=$2, icon=$3, color=$4, type=$5, is_favorite=$6, folder_id=$7, is_unread=$8, is_archived=$9, is_reading_list=$10, updated_at=now() WHERE id=$11 AND owner_id=$12").bind(&title).bind(desc.as_deref()).bind(&icon).bind(&color).bind(&type_).bind(is_fav).bind(folder_id).bind(is_unread).bind(is_archived).bind(is_reading_list).bind(id).bind(owner).execute(pool).await;
            if let Some(tags) = args.get("tags").and_then(|v| v.as_array()) {
                let _ = sqlx::query("DELETE FROM item_tags WHERE item_id=$1")
                    .bind(id)
                    .execute(pool)
                    .await;
                for t in tags {
                    if let Some(n) = t.as_str() {
                        if let Some(tid) = ensure_tag(pool, owner, n).await {
                            let _ = sqlx::query("INSERT INTO item_tags (item_id, tag_id) VALUES ($1,$2) ON CONFLICT DO NOTHING").bind(id).bind(tid).execute(pool).await;
                        }
                    }
                }
            }
            match fetch_item(pool, owner, id).await {
                Some(item) => {
                    json!({"content":[{"type":"text","text": serde_json::to_string_pretty(&item).unwrap()}], "structuredContent": {"item": item}})
                }
                None => err("not found"),
            }
        }
        "delete_item" => {
            let id = match args
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok())
            {
                Some(x) => x,
                None => return err("id required"),
            };
            let r = sqlx::query("DELETE FROM items WHERE id=$1 AND owner_id=$2")
                .bind(id)
                .bind(owner)
                .execute(pool)
                .await;
            if matches!(&r, Ok(res) if res.rows_affected() > 0) {
                state.metrics.inc1("items_deleted_total");
            }
            json!({"content":[{"type":"text","text":"deleted"}], "structuredContent": {"ok": true}})
        }
        "add_link" => {
            let id = match args
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok())
            {
                Some(x) => x,
                None => return err("id required"),
            };
            let url = normalize_url(args.get("url").and_then(|v| v.as_str()).unwrap_or(""));
            if url.is_empty() {
                return err("url required");
            }
            let tags = args
                .get("tags")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let _ = sqlx::query("INSERT INTO item_links (id, item_id, url, label, icon, tags, tags_text, sort_order) VALUES (gen_random_uuid(),$1,$2,$3,$4,$5,$6, (SELECT coalesce(max(sort_order),0)+1 FROM item_links WHERE item_id=$1)) ON CONFLICT (item_id, url) DO UPDATE SET label=excluded.label, icon=excluded.icon, tags=excluded.tags, tags_text=excluded.tags_text, updated_at=now()").bind(id).bind(&url).bind(args.get("label").and_then(|v| v.as_str())).bind(args.get("icon").and_then(|v| v.as_str())).bind(&tags).bind(tags.join(" ")).execute(pool).await;
            match fetch_item(pool, owner, id).await {
                Some(item) => {
                    json!({"content":[{"type":"text","text": serde_json::to_string_pretty(&item).unwrap()}], "structuredContent": {"item": item}})
                }
                None => err("not found"),
            }
        }
        "list_folders" => {
            let rows = crate::folders::list_folders(pool, owner).await;
            json!({"content":[{"type":"text","text": serde_json::to_string_pretty(&rows).unwrap()}], "structuredContent": {"folders": rows}})
        }
        "create_folder" => {
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let parent_id = args
                .get("parent_id")
                .and_then(|v| v.as_str())
                .and_then(|v| v.parse::<Uuid>().ok());
            let color = args.get("color").and_then(|v| v.as_str());
            let icon = args.get("icon").and_then(|v| v.as_str());
            match crate::folders::create_path(pool, owner, name, parent_id, color, icon).await {
                Ok(folder) => {
                    let rows = crate::folders::list_folders(pool, owner).await;
                    json!({"content":[{"type":"text","text":"folder created"}], "structuredContent": {"folder": folder, "folders": rows}})
                }
                Err(e) => err(&format!("{}: {}", e.code, e.message)),
            }
        }
        "update_folder" => {
            let id = match args
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(|v| v.parse::<Uuid>().ok())
            {
                Some(id) => id,
                None => return err("invalid id"),
            };
            let parent_id = match args.get("parent_id") {
                None => None,
                Some(Value::Null) => Some(None),
                Some(v) => match v.as_str().and_then(|s| s.parse::<Uuid>().ok()) {
                    Some(id) => Some(Some(id)),
                    None => return err("invalid parent_id"),
                },
            };
            let input = UpdateFolderInput {
                name: args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                color: args
                    .get("color")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                icon: args
                    .get("icon")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                parent_id,
                is_pinned: args.get("is_pinned").and_then(|v| v.as_bool()),
            };
            match crate::folders::update_folder(pool, owner, id, &input).await {
                Ok(folder) => {
                    let rows = crate::folders::list_folders(pool, owner).await;
                    json!({"content":[{"type":"text","text":"folder updated"}], "structuredContent": {"folder": folder, "folders": rows}})
                }
                Err(e) => err(&format!("{}: {}", e.code, e.message)),
            }
        }
        "reorder_folders" => {
            let parent_id = match args.get("parent_id") {
                None | Some(Value::Null) => None,
                Some(v) => match v.as_str().and_then(|s| s.parse::<Uuid>().ok()) {
                    Some(id) => Some(id),
                    None => return err("invalid parent_id"),
                },
            };
            let ids: Vec<Uuid> = args
                .get("ids")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().and_then(|s| s.parse::<Uuid>().ok()))
                        .collect()
                })
                .unwrap_or_default();
            match crate::folders::reorder_folders(pool, owner, parent_id, &ids).await {
                Ok(rows) => {
                    json!({"content":[{"type":"text","text":"folders reordered"}], "structuredContent": {"folders": rows}})
                }
                Err(e) => err(&format!("{}: {}", e.code, e.message)),
            }
        }
        "move_items" => {
            let item_ids: Vec<Uuid> = args
                .get("item_ids")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().and_then(|s| s.parse::<Uuid>().ok()))
                        .collect()
                })
                .unwrap_or_default();
            let folder_id = args
                .get("folder_id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok());
            match crate::folders::move_items(pool, owner, &item_ids, folder_id).await {
                Ok(moved) => {
                    json!({"content":[{"type":"text","text": format!("moved {moved} items")}], "structuredContent": {"moved": moved}})
                }
                Err(e) => err(&format!("{}: {}", e.code, e.message)),
            }
        }
        "list_reading_list" => {
            let archived = args
                .get("archived")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let items = list_items(
                pool,
                owner,
                None,
                None,
                None,
                false,
                ReadFilter::new(None, Some(archived), Some(true)),
            )
            .await;
            json!({"content":[{"type":"text","text": serde_json::to_string_pretty(&items).unwrap()}], "structuredContent": {"items": items}})
        }
        "add_to_reading_list" | "remove_from_reading_list" => {
            let enabled = name == "add_to_reading_list";
            let ids: Vec<Uuid> = args
                .get("item_ids")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().and_then(|s| s.parse::<Uuid>().ok()))
                        .collect()
                })
                .unwrap_or_default();
            if ids.is_empty() {
                return err("item_ids required");
            }
            match set_reading_list(pool, owner, &ids, enabled).await {
                Ok(updated) => {
                    json!({"content":[{"type":"text","text": format!("updated {updated} items")}], "structuredContent": {"ok": true, "updated": updated}})
                }
                Err(_) => err("failed to update reading list"),
            }
        }
        "list_tags" => {
            let rows: Vec<String> =
                sqlx::query_scalar("SELECT name FROM tags WHERE owner_id=$1 ORDER BY name")
                    .bind(owner)
                    .fetch_all(pool)
                    .await
                    .unwrap_or_default();
            json!({"content":[{"type":"text","text": serde_json::to_string_pretty(&rows).unwrap()}], "structuredContent": {"tags": rows}})
        }
        "get_stats" => {
            let c_items: i64 = sqlx::query_scalar("SELECT count(*) FROM items WHERE owner_id=$1")
                .bind(owner)
                .fetch_optional(pool)
                .await
                .ok()
                .flatten()
                .unwrap_or(0);
            let c_links: i64 = sqlx::query_scalar("SELECT count(*) FROM item_links l JOIN items i ON i.id=l.item_id WHERE i.owner_id=$1").bind(owner).fetch_optional(pool).await.ok().flatten().unwrap_or(0);
            let s = json!({"items": c_items, "links": c_links});
            json!({"content":[{"type":"text","text": serde_json::to_string_pretty(&s).unwrap()}], "structuredContent": s})
        }
        _ => err(&format!("unknown tool: {}", name)),
    }
}

fn err(msg: &str) -> Value {
    json!({"content":[{"type":"text","text": msg}], "isError": true})
}
