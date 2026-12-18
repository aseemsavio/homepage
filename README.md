# linq

A self-hosted bookmark and link manager written in Rust. Runs as a single
static binary with a React UI, a REST API, and an MCP server for AI clients. No
images, no local accounts, no shared state. Identity comes from your own OIDC
provider.

![Home palette, dark](docs/assets/home-recents-dark.png)

## Home

Home is a command palette. It opens with your three most used items and two
most recently used. Start typing to search titles, notes, folders, tags, link
labels and URLs. Typo tolerance is on. Up and Down move through results, Enter
opens the highlighted one, Left and Right switch between its links, and Escape
returns to the empty state. Desktops show a cached preview of the hovered item.
Search terms stay in the URL, so refresh and back/forward behave.

Paste a URL, IP, `localhost`, or hostname and linq offers to add it. Existing
URLs open the item. New URLs go through the add form with the URL normalized
and the title prefilled from the page.

![Search, dark](docs/assets/home-search-dark.png)

## Library

An item collects all the addresses that point to the same thing: direct IP,
VPN address, public URL. Each link has its own label, icon, and tags. One link
is marked primary and opens on click. URLs are normalized on save: IPs,
`localhost`, and IPv6 get `http://`, domains get `https://`, existing schemes
are kept.

![Library, dark](docs/assets/library-dark.png)

Cards show an icon, a title, and a single line of context. Details live in the
item sheet: description, folder, tags, every link and its tags, and a primary
Open button. Hovering a card shows a server-fetched OpenGraph thumbnail of the
primary link. Private and loopback ranges are blocked by default, so the
browser never talks to third-party sites. The library also has All, Apps,
Links, Favorites and Reading list tabs, an Archive view, a saved reading-list
flag independent of unread/read with MCP tools, unread/read and archive
actions on cards and in the item sheet, collapsible nested folders (path create,
drag to reorder/nest, icons and colors, pinning, drag items between folders),
pagination, and keyboard navigation. Settings has a minimal preferences page,
including an optional Mark read on open toggle (on by default).

![Item detail, dark](docs/assets/detail-dark.png)

## Import and export

Settings has a guided import flow for Netscape HTML (Safari, Chrome, Firefox,
Raindrop and Pinboard HTML exports), Pocket CSV, Raindrop CSV, Pinboard JSON
and linq JSON archives. Files are parsed and checked for exact, normalized and
within-file URL duplicates before anything is written. Review the preview and
choose Skip, Replace, Merge or Import anyway per row or as a default. Imports
run as durable Postgres-backed background jobs with per-user limits, per-row
error reporting, folder reuse and paced background metadata enrichment
(title, description, favicon, preview) with retry and SSRF protection.

Settings can also export bookmarks as Netscape HTML or a full linq JSON
archive. Exports stream from Postgres per user, include folders, links, tags,
descriptions, read/archive state and timestamps, and optional archived items.
See [docs/API.md](docs/API.md) and [docs/PRODUCTION.md](docs/PRODUCTION.md)
for formats, limits and backup/restore steps.

## Safari extension

A minimal Safari Web Extension lives in
[`extensions/safari/`](extensions/safari/). Clicking the toolbar button or
pressing `Option+Shift+L` opens a save dialog prefilled with the active tab's
title and URL, with folder and tag autocomplete. It only saves links and uses
your normal linq browser login, with no search or library browsing. Build and
install steps are in [extensions/safari/README.md](extensions/safari/README.md).

## AI agents and MCP

linq exposes a Streamable HTTP MCP server at `/mcp`. Agents work against the
same database as the UI, so they can search, create, update, and delete real
bookmarks instead of inventing URLs.

Tools: `list_items`, `search_items`, `get_item`, `create_item`, `quick_create`,
`update_item`, `delete_item`, `add_link`, `list_folders`, `create_folder`,
`update_folder`, `reorder_folders`, `move_items`, `list_reading_list`,
`add_to_reading_list`, `remove_from_reading_list`,
`list_tags`, `get_stats`.

MCP clients authenticate through a built-in OAuth 2.1 flow with PKCE and
dynamic client registration. An unauthenticated call returns `401` with
discovery metadata, the client registers, the user signs in at your IdP, and
linq shows a consent screen with the client name, redirect host, and scopes
before issuing a token. No personal access tokens to create or rotate. Your
IdP's Bearer tokens also work directly.

Point any MCP client at `https://linq.example.com/mcp`:

**Claude Code**

```bash
claude mcp add --transport http linq https://linq.example.com/mcp
# then run /mcp and sign in
```

**Cursor** (`~/.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "linq": { "url": "https://linq.example.com/mcp" }
  }
}
```

**OpenCode** (`opencode.json`)

```json
{
  "mcp": {
    "linq": { "type": "remote", "url": "https://linq.example.com/mcp" }
  }
}
```

If a client cannot perform OAuth, add its redirect origins to
`OAUTH_ALLOWED_REDIRECT_ORIGINS`. Loopback and custom schemes are allowed by
default. Recents are never exposed over MCP.

## Security

linq has no password database. There is no signup form, no reset flow, and no
hash to steal. Authentication is delegated to an OpenID Connect provider you
control, so MFA, passkeys, lockout, recovery, and account lifecycle stay with
the IdP your security team already audits.

- ID tokens and access tokens are validated against the provider's JWKS, issuer,
  expiry, and audience. Unverified email addresses are rejected unless
  explicitly allowed.
- Sessions are signed `HttpOnly` cookies with `SameSite=Lax`. Over HTTPS they
  use the `__Host-` prefix. Production startup refuses placeholder secrets and
  refuses `COOKIE_SECURE=false` on an HTTPS origin.
- Two roles: users see only their own data; admins are defined by exact email
  match or exact IdP role match. Admin impersonation is off by default. When
  enabled it is audited and rejected for non-admins with `403`.
- Security headers and Origin checks run on every request. Logs and metrics
  never include tokens, cookies, user identities, or raw paths.
- Preview fetching refuses loopback, RFC1918, link-local, and cloud metadata
  addresses unless `PREVIEW_ALLOW_PRIVATE=true`.

Tested with Zitadel. Keycloak, Authentik, Pocket ID, Okta, Entra ID, Auth0,
and Google work with environment changes. See [docs/AUTH.md](docs/AUTH.md).

## Configuration

Everything is configured through environment variables. Full notes are in
[docs/CONFIGURATION.md](docs/CONFIGURATION.md).

### Core

| Variable | Default | Purpose |
|---|---|---|
| `DATABASE_URL` | `postgres://linq:linq@localhost:5432/linq` | Postgres connection string |
| `BIND_ADDR` | `0.0.0.0:3000` | Listen address |
| `PUBLIC_ORIGIN` | `http://localhost:3000` | Canonical external origin. HTTPS enables production guards, secure cookies, and HSTS |
| `APP_ENV` | `development` | Set `production` for strict startup checks |
| `DISABLE_AUTH` | `false` | Local smoke tests only. Never use in production |

### OpenID Connect

| Variable | Default | Purpose |
|---|---|---|
| `OIDC_ISSUER` | none | Browser-facing issuer URL, must match discovery `iss` |
| `OIDC_ISSUER_INTERNAL` | none | In-cluster issuer for server-side calls, e.g. `http://zitadel:8080` |
| `OIDC_CLIENT_ID` | none | Client ID and expected token audience |
| `OIDC_CLIENT_SECRET` | none | Client secret |
| `OIDC_REDIRECT_URI` | `{PUBLIC_ORIGIN}/auth/callback` | Must match the URI registered at the IdP |
| `OIDC_SCOPES` | `openid profile email offline_access` | Requested scopes |
| `OIDC_EXTRA_AUDIENCES` | none | Additional accepted token audiences, comma separated |
| `OIDC_ADMIN_ROLES` | `admin` | Exact role names that grant admin, comma separated |
| `OIDC_ALLOW_UNVERIFIED_EMAIL` | `false` | Allow logins without `email_verified`. Do not enable in production |

### Sessions and roles

| Variable | Default | Purpose |
|---|---|---|
| `SESSION_SECRET` | falls back to `OIDC_CLIENT_SECRET`, then a dev placeholder | Signs session cookies and bridge tokens. Use a long random value (`openssl rand -hex 32`) |
| `SESSION_TTL_HOURS` | `720` (30 days) | Browser session lifetime in hours. Sets both the session JWT expiration and cookie `Max-Age`. Must be a positive integer |
| `COOKIE_SECURE` | `true` on HTTPS origins | Secure cookie flag. HTTPS with `false` fails startup |
| `ADMIN_EMAILS` | none | Admin emails, comma separated, case insensitive |
| `IMPERSONATION_ENABLED` | `false` | Enables admin impersonation and its audit trail |

### MCP and previews

| Variable | Default | Purpose |
|---|---|---|
| `OAUTH_ALLOWED_REDIRECT_ORIGINS` | none | Extra redirect origins for MCP client registration, comma separated |
| `PREVIEW_ALLOW_PRIVATE` | `false` | Allow preview fetches to reach private, loopback, and metadata addresses |

### Import and export

Normal JSON API requests are limited to 1 MiB and time out after 30 seconds.
Imports use their own byte limit and timeout; exports are GET downloads that
stream from Postgres without a request body or the 30 second limit.

| Variable | Default | Purpose |
|---|---|---|
| `IMPORT_MAX_FILE_BYTES` | `26214400` (25 MiB) | Maximum import upload size. Clamped between 1 and 100 MiB. Raise your reverse proxy body limit to match if you increase it |
| `IMPORT_MAX_ITEMS` | `20000` | Maximum bookmark rows accepted in one import file (1 to 100000) |
| `IMPORT_RATE_LIMIT_PER_HOUR` | `20` | Maximum import uploads per user per rolling hour |
| `METADATA_FETCH_INTERVAL_MS` | `250` | Pause between background metadata fetches after import; set to `0` only for local tests |

### Observability

| Variable | Default | Purpose |
|---|---|---|
| `LOG_FORMAT` | `json` | `json` or `pretty` |
| `LOG_LEVEL` | `info` | Log filter, also accepts `RUST_LOG` |
| `METRICS_TOKEN` | none | Bearer token required for `/metrics`. Unset leaves it open |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | none | Enables OTLP export |
| `OTEL_EXPORTER_OTLP_PROTOCOL` | `http/protobuf` | `http/protobuf`, `http/json`, or `grpc` |
| `OTEL_SERVICE_NAME` | `linq` | Service name resource attribute |
| `OTEL_RESOURCE_ATTRIBUTES` | none | Extra resource attributes, `k=v` |
| `OTEL_TRACES_SAMPLER` | `parentbased_always_on` | Sampler type |
| `OTEL_TRACES_SAMPLER_ARG` | none | Sampler argument |
| `LINQ_VERSION` | build tag | Version shown in the UI, `/metrics`, and MCP |
| `LINQ_GIT_SHA` | none | Build-time commit stamp for `/metrics` |

## Footprint

One Rust service handles the UI, REST API, and MCP in a single process. In
production it idles around 1.8 MiB of memory and peaks under 0.001 CPU cores.
A 100 m CPU and 64 MiB memory request is generous. The container is a small
static binary with no shell, no package manager, and no sidecars.

![Memory usage over 24 hours](docs/assets/footprint-memory.png)

![CPU usage over 24 hours](docs/assets/footprint-cpu.png)

## Operations

linq is stateless. Sessions are signed cookies, tokens are verified against the
IdP, and all state lives in Postgres. Replicas share no local state, so it
scales horizontally behind a Service with no sticky sessions and no Redis.
`/healthz` and `/readyz` are available for probes, with `/readyz` checking the
database. Migrations are forward-only and idempotent; with many replicas,
apply them once from a Job before starting pods. Rate limiting is intentionally
left to your ingress, which keeps limits consistent across replicas. Normal
JSON API request bodies are limited to 1 MiB and time out after 30 seconds.
Import uploads use `IMPORT_MAX_FILE_BYTES` (default 25 MiB) with a 120 second
timeout, and export downloads stream without the 30 second timeout.

More documentation:

- [Configuration reference](docs/CONFIGURATION.md)
- [Production deployment](docs/PRODUCTION.md)
- [Authentication and OAuth bridge](docs/AUTH.md)
- [REST and MCP API](docs/API.md)
- [Security policy](SECURITY.md)
- [Contributing](AGENTS.md) and [design system](DESIGN.md)

Released images: `ghcr.io/aseemsavio/linq:latest` for `linux/amd64` and
`linux/arm64`. License: MIT ([LICENSE](LICENSE)).
