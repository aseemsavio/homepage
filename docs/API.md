# API, MCP and ops endpoints

Same auth everywhere: OIDC cookie session for the web UI, Bearer tokens
(Zitadel/JWT or opaque, or bridge JWTs) for API and MCP. See [AUTH.md](AUTH.md).

## REST (`/api/*`)

```
GET    /api/me                                   # current/effective user, impersonation state, settings.mark_read_on_open
PATCH  /api/me                                   {mark_read_on_open: bool}
POST   /api/extension/connect                     # Safari extension login (cookie session only): returns {token, expires_at, user:{id,email,display_name}} (Cache-Control: no-store)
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
GET    /api/items/{id}/links/{link_id}/favicon   # cached favicon bytes from background metadata fetch
POST   /api/imports?filename=name.csv            # upload raw file bytes; staged for duplicate review (larger body limit)
GET    /api/imports/current                      # active import, or the most recent one
GET    /api/imports/{id}?page=&page_size=&filter=all|duplicates|errors
POST   /api/imports/{id}/commit                  {default_duplicate_action, decisions?: [{row_id, action}]}
DELETE /api/imports/{id}                         # cancel an import that is awaiting review
GET    /api/export/netscape?include_archived=true|false
GET    /api/export/archive?include_archived=true|false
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

## Safari extension

The Safari Web Extension in [`extensions/safari/`](../extensions/safari/) saves
links only: a toolbar popup (also opened by the keyboard shortcut) with the
active tab's title and URL prefilled, folder autocomplete and tag chips. It
signs in through the browser at `/extension/connect`, stores the Bearer token
in extension storage, and calls `POST /api/items/quick`. It has no search or
library browsing. Mutating API calls from an extension origin are accepted only
when they carry a Bearer token; web-page CSRF protection is unchanged.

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

### Import

All import routes are owner-scoped and authenticated like the rest of `/api`.
Uploads accept raw file bytes (not multipart) with an optional `filename`
query parameter. The format is detected from the content, not the filename.

Supported formats and mappings (ZIP containers such as Pocket's split CSV
download or Safari's zipped export are rejected with a hint to unzip and
upload the HTML or CSV inside):

| Format | Detection | Preserved fields |
|---|---|---|
| Netscape HTML (`netscape_html`) | `<!DOCTYPE NETSCAPE-Bookmark-file-1>` / bookmark HTML | Nested folder tree from `H3`/`DL`, `A` titles, `HREF`, `ADD_DATE`, `LAST_MODIFIED`, `TAGS`, `TOREAD` and `DD` descriptions. Embedded `ICON` data URIs are ignored without loading them into memory. Covers Safari, Chrome, Firefox, Pinboard HTML and Raindrop HTML exports. |
| Pocket CSV (`pocket_csv`) | `url` plus `time_added`, `status` or `tags` | Header read by column name, both 5-column and legacy 6-column `cursor` shapes. `tags` split on `|` (or comma when no pipe), `time_added` Unix seconds, `status=unread` sets unread, `status=archive` sets archived. |
| Raindrop CSV (`raindrop_csv`) | `url` plus `excerpt`, `cover`, `highlights`, `folder`, `created` or `favorite` | `title`, `tags` (comma separated), `folder` path split on `/` (`Unsorted` means Home), `created` ISO 8601, `favorite` boolean, `note` and `excerpt` combined into the item description when both exist. |
| Pinboard JSON (`pinboard_json`) | top-level JSON array | `href` (scheme defaulted like all linq URLs), `description` as title (boolean `false` becomes empty), `extended` as description, whitespace-separated `tags`, ISO `time`, `toread=yes` sets unread. |
| linq JSON archive (`linq_json`) | object with `format: "linq-archive"` and `version: 1` | Folders (resolved by tree path), item metadata, multiple links, labels, tags, favorites, unread/read/archive/reading-list state and source timestamps. |

Imports are staged in `import_rows`; no items, folders or tags are written
during upload. Upload returns `201 {"import": {...}}` with totals and duplicate
classification. Rows with invalid or unsupported URLs are stored as visible row
errors and do not abort the rest of the file.

Duplicate detection compares both the exact stored URL and a canonical URL key
(scheme/host case, default port, fragment and trailing slash) against existing
links, and also flags copies within the same file (`exact`, `normalized`,
`within_file`). `POST /api/imports/{id}/commit` accepts a
`default_duplicate_action` and optional per-row `decisions`; actions are:

- `skip`: leave the existing item untouched (default)
- `replace`: overwrite item metadata, flags, tags and the matched link from the row
- `merge`: keep the existing title and read state, union tags, combine non-empty descriptions, add missing links and OR favorites
- `import_anyway`: create a new item even though a duplicate exists

The commit returns `202` with status `processing` and runs in the durable
background job queue. Poll `GET /api/imports/{id}` until `completed` or
`failed`. Folders are created top-down and reused by path, so re-importing the
same file with duplicates skipped does not create duplicate folders or items.
Per-row results (`imported`, `skipped`, `replaced`, `merged`, `error`) and
error messages are available via `GET /api/imports/{id}` (filter
`all`, `duplicates` or `errors`; `page_size` defaults to 50, max 200).

Limits: upload size defaults to 25 MiB (`IMPORT_MAX_FILE_BYTES`), row count to
20,000 (`IMPORT_MAX_ITEMS`), and one active import per user (database unique
constraint, `409 import_in_progress`). Uploads are limited per user per rolling
hour (`IMPORT_RATE_LIMIT_PER_HOUR`, default 20, `429 rate_limited`). Failed or
cancelled uploads do not hold the active slot. Completed/cancelled/failed
imports older than 7 days are cleaned up opportunistically.

After commit, each imported link gets a durable `metadata_fetch` job. The
worker fetches title, description, site name, OpenGraph preview and favicon
with the same SSRF-guarded, pinned, size-capped path as previews, paces fetches
(`METADATA_FETCH_INTERVAL_MS`, default 250ms), and retries transient failures
with backoff (up to 4 attempts). It only fills a title that still looks like
the URL/host fallback and only fills an empty description, so user data is not
overwritten. Favicon bytes are served by
`GET /api/items/{id}/links/{link_id}/favicon`; images are never hot-linked.

### Export

`GET /api/export/netscape` streams Netscape bookmark HTML; it includes the
folder tree, one entry per item link, titles, tags, descriptions, dates and
unread `TOREAD` state. Items in the default Home folder are written at the top
level so importing the file back into linq lands in Home.

`GET /api/export/archive` streams a linq JSON archive:
`{format: "linq-archive", version: 1, exported_at, include_archived, folders:
[...], items: [...]}`. Folders include ids, names, parent ids, ordering, pin and
default flags, colors, icons and timestamps. Items include title, description,
icon, color, type, folder id/path, favorite, unread, archived and reading-list
flags, item tags, all links (url, label, icon, link tags, sort order and link
timestamps) and created/updated timestamps. Tokens, sessions, passwords and
other users' data are never included. Both exports accept
`include_archived=false` to omit archived items (default includes them) and are
streamed from Postgres in chunks without loading the library into memory; they
are not subject to the 30 second JSON API timeout.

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
