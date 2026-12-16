# API, MCP and ops endpoints

Same auth everywhere: OIDC cookie session for the web UI, Bearer tokens
(Zitadel/JWT or opaque, or bridge JWTs) for API and MCP. See [AUTH.md](AUTH.md).

## REST (`/api/*`)

```
GET    /api/me                                   # current/effective user, impersonation state, settings.mark_read_on_open
PATCH  /api/me                                   {mark_read_on_open: bool}
GET    /api/users?q=                             # admin only (403 otherwise); basic user info + counts
GET    /api/items?folder=&type=app|link&tag=&favorite=&unread=&archived=&reading_list=
GET    /api/version                               # running build: {version, repo, git_sha?}
GET    /api/items/{id}
POST   /api/items          {title, description?, icon?, type?, color?, folder_id?|folder_name?, tags?, links?: [{url,label?,icon?,tags?}], url?}
POST   /api/items/quick    {url, title?, description?, icon?, type?, color?, folder_id?|folder_name?, tags?, link_label?, link_icon?, link_tags?}
PATCH  /api/items/{id}
POST   /api/items/move       {item_ids: [...], folder_id?}   # bulk move; omitted folder_id = Home
POST   /api/items/reading-list {item_ids: [...], enabled}    # add/remove saved reading-list items
DELETE /api/items/{id}
POST   /api/items/{id}/links          {url, label?, icon?, tags?}
DELETE /api/items/{id}/links/{link_id}
GET    /api/folders
POST   /api/folders          {name: "a/b/c"|name, parent_id?, color?, icon?}  # path creates nested folders
PATCH  /api/folders/{id}     {name?, parent_id? (null = top level), is_pinned?, color?, icon?}
POST   /api/folders/reorder  {parent_id?, ids: [...]}  # full sibling order
DELETE /api/folders/{id}     # only empty, non-Home folders
GET    /api/tags     POST /api/tags      # response includes created: true|false
GET    /api/recent                       # UI only: 3 most used + 2 last used items (all their links)
POST   /api/recent                       {item_id, link_id}
GET    /api/search?q=&page=1&page_size=10&unread=&archived=&reading_list= # typo-tolerant, all fields, paginated (page_size max 50)
GET    /api/link-title?url=                      # best-effort page title for the add-link UI (guarded, SSRF-safe)
GET    /api/autocomplete?kind=tag|folder|title|url&q=
POST   /api/items/{id}/links/{link_id}/preview   # fetch + cache the OpenGraph thumbnail (hover on a card, desktop)
GET    /api/items/{id}/links/{link_id}/preview   # cached thumbnail bytes, served by linq (404 when none)
GET    /api/stats
GET    /api/healthz
```

URLs are normalized on every write (IP/localhost/IPv6 to `http://`, else
`https://`, schemes preserved). Errors are JSON `{error, error_description}`;
500s are generic (`internal server error`) with details only in server logs.

### Search pagination

`GET /api/search` accepts `q`, `page` (default 1), and `page_size` (default
10, maximum 50). It returns `{query, page, page_size, total, total_capped,
count, has_more, items}`. The ranked page is capped at 500 hits, so a capped
response reports `total_capped: true` and the UI shows `500+`. Blank `q`,
`page < 1`, or a page past the window return `400`. Responses carry
`Cache-Control: private, no-store`.

Impersonation: off by default. When `IMPERSONATION_ENABLED=true`, admins send
`X-Impersonate-Email` (or `-Sub`, `-User-Id`); the `/admin` Users page does
this from the UI with a banner and Exit. When off, impersonation headers are
ignored, `/api/me` reports `can_impersonate: false`, and the UI hides
impersonation controls while admins can still browse `/api/users` and view
basic user information. Non-admins get `403`.

## MCP (`POST /mcp`, Streamable HTTP)

Unauthenticated calls return `401` with
`WWW-Authenticate: Bearer resource_metadata="{PUBLIC_ORIGIN}/.well-known/oauth-protected-resource"`.

Tools: `list_items`, `search_items`, `get_item`, `create_item`,
`quick_create`, `update_item`, `delete_item`, `add_link`, `list_folders`,
`create_folder`, `update_folder`, `reorder_folders`, `move_items`, `list_reading_list`,
`add_to_reading_list`, `remove_from_reading_list`, `list_tags`, `get_stats`. Recents are intentionally not exposed to MCP.

### Read-later state

Items carry `is_unread`, `is_archived` and `is_reading_list` (all additive). Existing items are
read and not archived after migration; new items default to unread and not
archived (`is_unread=true`, `is_archived=false`) and create calls may override
either flag. `is_reading_list` is a separate saved-list flag independent of
unread/read and archived state; new items default false and can be added/removed
by PATCH or the bulk reading-list endpoint. `PATCH /api/items/{id}` toggles all
three flags. List and search filters use the same contract: `archived` absent or
`false` excludes archived items, `archived=true` returns only archived; `unread`
absent returns both, `unread=true` returns unread only, `unread=false` returns
read only; `reading_list=true|false` filters on the saved flag. Recents are
unchanged. `GET/PATCH /api/me` expose `settings.mark_read_on_open` (default true);
when enabled the UI marks an unread item read when its primary link is opened
from a card or the item sheet. MCP mirrors
the fields, filters and update flags on `list_items`, `search_items`,
`create_item`, `quick_create` and `update_item`. Dedicated tools
`list_reading_list`, `add_to_reading_list` and `remove_from_reading_list`
manage the saved reading list.

### Nested folders

Folders form a tree with `parent_id` (null = top level), per-parent `sort_order`
and `is_pinned`. The Home folder is always a top-level folder and cannot be
moved or deleted. Names are trimmed, case-sensitive, 1-100 characters, and may
not contain `/`; uniqueness is per parent. Missing parents in a path such as
`media/movies` are created top-down in one transaction; existing segments are
reused. Nesting is limited to 8 levels. Moving a folder into itself or a
descendant returns `400 {"error":"cycle"}`; depth overflow returns
`depth_exceeded`; non-empty deletes return `409 folder_not_empty`; invalid
names return `invalid_name`. Folder operations are owner-scoped and unknown or
foreign folders return 404.

Discovery: `/.well-known/oauth-protected-resource` (advertises the bridge as authorization server),
`/.well-known/oauth-authorization-server`, `/.well-known/openid-configuration`.
Bridge registration/consent/token flow: see [AUTH.md](AUTH.md).

### Hosted clients and pre-registered clients

Supported out of the box: Claude (fixed exact callback), plus any client that
can use a loopback or custom-scheme redirect via dynamic registration (Cursor,
OpenCode, VS Code). Gemini asks for a client id and secret instead, because its
callback embeds the user's own Google account id, so register the exact URI it
shows:

```bash
linq oauth-client add --name Gemini \
  --redirect-uri "https://oauth-redirect.googleusercontent.com/r/user_bound_custom-mcp-<yours>"
```

Run it where the app can reach the database (`docker compose exec app /linq
oauth-client add ...` or `kubectl exec deploy/linq -- /linq oauth-client add ...`).
It prints `client_id` and `client_secret` once and stores only the secret hash.
There is no HTTP endpoint or web UI for this, and no rebuild is needed. Full
detail, revoking a client, and the exact redirect allowlist rules live in
[AUTH.md](AUTH.md#supported-hosted-clients).

## Ops endpoints

| Endpoint | Auth | Purpose |
|---|---|---|
| `GET /healthz` | none | Liveness. Plain `ok` |
| `GET /readyz` | none | Readiness: `SELECT 1` against Postgres (2s timeout), 503 when down |
| `GET /metrics` | optional `METRICS_TOKEN` bearer | Prometheus text. See PRODUCTION.md for series |
| `GET /robots.txt` | none | `Disallow: /` (private app) |
| `linq healthcheck` | n/a | Subcommand used by Docker `HEALTHCHECK` (std TCP probe of `/healthz`) |
