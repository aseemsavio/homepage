# homepage

A snappy homelab homepage/bookmarks app. One Rust binary (Axum) serves the React UI, the REST API, and an MCP server. Minimal, fast, no images — just text and icons (Lucide).

## Stack

- **Backend:** Rust + Axum (single binary, frontend embedded via `rust-embed`)
  - `GET /` — React SPA
  - `/api/*` — REST API
  - `/mcp` — MCP (Streamable HTTP) server
  - `/auth/*` — OIDC web flow (cookie session)
  - `/oauth/*` — OAuth 2.1 bridge for MCP clients (Cursor etc.) + dynamic client registration
  - `/.well-known/*` — OAuth/OIDC discovery
- **Frontend:** React + Vite + Lucide (system font, CSS variables, dark/light, mobile responsive, autocomplete search, 3-step add wizard)
- **Database:** Postgres 16 (`pg_trgm` + trigram indexes; fuzzy search runs in Rust for typo tolerance)
- **Auth:** OIDC only. First-class Zitadel; any OIDC provider works. Cookie session for web, Bearer tokens for API/MCP. Admin impersonation via `X-Impersonate-Email` / `-Sub` / `-User-Id`.

## Model

Top level is `apps` vs `links`: URLs with ≤1 path segment are **apps** (`https://plex.example.com`), deeper paths are **links** (`https://…/auth/login`) — auto-detected, overridable. Items have folders (default `Home`), tags, color/icon, and **multiple links** (e.g. tailscale / direct IP / public), each link with its own label/icon/tags.

## Local development (Docker)

```bash
cp .env.example .env   # fill OIDC client id/secret after Zitadel setup (below)
docker compose up -d --build
curl http://localhost:3000/api/healthz
```

Services:

| URL | What |
|---|---|
| http://localhost:3000 | **App** (UI + `/api` + `/mcp`) |
| http://localhost:8080/ui/console | Zitadel console |
| http://localhost:8080 | Zitadel OIDC issuer |
| `postgres://postgres:postgres@localhost:5432` | Postgres (`homepage` + `zitadel` DBs) |

Volumes persist: `pgdata` (all data) + `zitadelcerts`.

### Zitadel setup

```bash
./scripts/setup-zitadel.sh   # waits for Zitadel, prints the console steps
```

Then in the console (login `zitadel-admin@zitadel.localhost` / `Password1!`):

1. Create org `homelab` (primary domain `homelab.local`)
2. Create project `homepage`
3. Create OIDC app `homepage-web` (Code + PKCE, `dev_mode` on for local `http`):
   - Redirect URIs: `http://localhost:3000/auth/callback`, `http://localhost:3000/oauth/callback`, `http://localhost:3080/auth/callback`, `http://localhost:3080/oauth/callback`
   - Response types: `Code` only; Grant types: `Authorization Code`, `Refresh Token`
4. Copy `client_id`/`client_secret` into `.env` (`OIDC_CLIENT_ID`/`OIDC_CLIENT_SECRET`), `docker compose up -d app`
5. Create users in org `homelab` (verified email + initial password set with no email): `admin@homelab.local`, `user@homelab.local`

> This repo's volumes already contain the completed setup. For a fresh DB, redo steps 1–5 (or use the Management API as done during development).

Local test users (first login may ask to change password — that is Zitadel's one-time policy):

| User | Password |
|---|---|
| `admin@homelab.local` (admin + impersonation) | `Password1!` → changed to `Password1!New` on first login |
| `user@homelab.local` | `Password1!` → changed to `Password1!New` on first login |
| `zitadel-admin@zitadel.localhost` (console only) | `Password1!` |

## MCP

Point Cursor (or any MCP client) at **http://localhost:3000/mcp**.

- Unauthenticated calls return `401` + `WWW-Authenticate: Bearer resource_metadata="http://localhost:3000/.well-known/oauth-protected-resource"`.
- `GET /.well-known/oauth-protected-resource` advertises `authorization_servers: ["http://localhost:8080"]`, so clients can talk to Zitadel directly with OIDC tokens (validated via JWKS + `userinfo`, including opaque access tokens).
- Alternatively clients use the bridge: `POST /oauth/register` (RFC 7591) → `GET /oauth/authorize` (auto-approves when the browser has a homepage session) → `POST /oauth/token`. Tokens from the bridge are accepted on `/mcp` and `/api` alongside Zitadel tokens.

Tools: `list_items`, `search_items`, `get_item`, `create_item`, `quick_create`, `update_item`, `delete_item`, `add_link`, `list_folders`, `create_folder`, `list_tags`, `get_stats`.

Quick check:

```bash
curl -X POST http://localhost:3000/mcp -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}'
# 401 without a token (expected). With a Bearer token or session cookie it returns serverInfo.
```

## API (same auth as MCP)

```
GET    /api/me
GET    /api/items?folder=&type=app|link&tag=&favorite=
GET    /api/items/{id}
POST   /api/items          {title, description?, icon?, type?, folder_id?|folder_name?, tags?, links?: [{url,label?,icon?,tags?}], url?}
POST   /api/items/quick    {url, title?, description?, icon?, type?, folder_name?, tags?, link_label?, link_icon?, link_tags?}
PATCH  /api/items/{id}
DELETE /api/items/{id}
POST   /api/items/{id}/links          {url, label?, icon?, tags?}
DELETE /api/items/{id}/links/{link_id}
GET    /api/folders  POST /api/folders  DELETE /api/folders/{id}
GET    /api/tags
GET    /api/search?q=plx     # typo-tolerant over titles/links/descriptions/tags
GET    /api/autocomplete?kind=tag|folder|title|url&q=
GET    /api/stats   GET /api/users (admin)
```

Impersonation: admins (`ADMIN_EMAILS` or `is_admin`) send `X-Impersonate-Email` (or `-Sub`/`-User-Id`). The UI exposes this under the account menu; a banner + Exit button appear when active.

## Frontend notes

- Center search bar, autocomplete dropdown under the input (`/api/search`, debounced), Enter opens the best match, arrows navigate, `⌘K`/`/` focuses.
- Add wizard: (1) paste link → (2) title + icon + link label/tags → (3) details (folder/tags/color). **Create now** after step 2 needs only link + title.
- Cards: icon tile, title, description, link chips, tags, folder. `•••` hides secondary actions.
- Dark/light with `data-theme`, persisted in `localStorage`.

## Without Docker (host binary)

```bash
npm --prefix web install && npm --prefix web run build   # builds web/dist (embedded)
cargo build --release
DATABASE_URL=postgres://postgres:postgres@localhost:5432/homepage \
OIDC_ISSUER=http://localhost:8080 \
OIDC_CLIENT_ID=… OIDC_CLIENT_SECRET=… \
./target/release/homepage
# Set DISABLE_AUTH=true to bypass OIDC locally (dev user, smoke tests only).
```

## Environment

| Var | Purpose |
|---|---|
| `DATABASE_URL` | Postgres connection string |
| `BIND_ADDR` / `PUBLIC_ORIGIN` | Listen address / canonical origin |
| `OIDC_ISSUER` | Browser-facing OIDC issuer (must match discovery `iss`) |
| `OIDC_ISSUER_INTERNAL` | Server-side issuer inside Docker (`http://zitadel:8080`); empty on host runs |
| `OIDC_CLIENT_ID` / `OIDC_CLIENT_SECRET` / `OIDC_REDIRECT_URI` / `OIDC_SCOPES` | OIDC app config |
| `SESSION_SECRET` | Signs the web session cookie and MCP bridge JWTs |
| `ADMIN_EMAILS` | Comma-separated admin emails (impersonation) |
| `COOKIE_SECURE` / `DISABLE_AUTH` | Cookie `Secure` flag / dev bypass (smoke tests only) |
