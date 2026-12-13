# homepage

A snappy homelab homepage and bookmarks app. One Rust binary (Axum) serves the React UI, the REST API, and an MCP server. Minimal, fast, no images: text and Lucide icons only. The interface follows the Spotify design system saved in [DESIGN.md](DESIGN.md): near-black canvas, green functional accent, pill geometry.

## Stack

- **Backend:** Rust + Axum (single binary, frontend embedded via `rust-embed`)
  - `GET /`: React SPA
  - `/api/*`: REST API
  - `/mcp`: MCP (Streamable HTTP) server
  - `/auth/*`: OIDC web flow (cookie session)
  - `/oauth/*`: OAuth 2.1 bridge for MCP clients (Cursor etc.) + dynamic client registration
  - `/.well-known/*`: OAuth/OIDC discovery
- **Frontend:** React + Vite + Lucide (system font, CSS variables, dark default with light option, mobile responsive, command palette search, animated 3-step add sheet)
- **Database:** Postgres 16 (`pg_trgm` + trigram indexes; fuzzy search runs in Rust for typo tolerance)
- **Auth:** OIDC only. First-class Zitadel; any OIDC provider works. Cookie session for web, Bearer tokens for API/MCP. Admin impersonation via `X-Impersonate-Email` / `-Sub` / `-User-Id`.

## Model

Top level is `apps` vs `links`: URLs with 1 or 0 extra path segments are **apps** (`https://plex.example.com`), deeper paths are **links** (`https://.../auth/login`). Auto-detected, overridable. Items have folders (default `Home`), tags, icon, and **multiple links** (tailscale, direct IP, public), each link with its own label, icon and tags.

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

> This repo's volumes already contain the completed setup. For a fresh DB, redo steps 1 to 5 (or use the Management API as done during development).

Local test users (first login may ask to change password, which is Zitadel's one-time policy):

| User | Password |
|---|---|
| `admin@homelab.local` (admin + impersonation) | `Password1!New` |
| `user@homelab.local` | `Password1!New` |
| `zitadel-admin@zitadel.localhost` (console only) | `Password1!` |

## MCP

Point Cursor (or any MCP client) at **http://localhost:3000/mcp**.

- Unauthenticated calls return `401` + `WWW-Authenticate: Bearer resource_metadata="http://localhost:3000/.well-known/oauth-protected-resource"`.
- `GET /.well-known/oauth-protected-resource` advertises `authorization_servers: ["http://localhost:8080"]`, so clients can talk to Zitadel directly with OIDC tokens (validated via JWKS and `userinfo`, including opaque access tokens).
- Alternatively clients use the bridge: `POST /oauth/register` (RFC 7591), `GET /oauth/authorize` (auto-approves when the browser has a homepage session), `POST /oauth/token`. Bridge tokens work on `/mcp` and `/api` alongside Zitadel tokens.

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
GET    /api/tags     POST /api/tags
GET    /api/recent            # 3 most used + 2 last used links (UI only)
POST   /api/recent            {item_id, link_id}
GET    /api/search?q=plx     # typo-tolerant across title, description, folder, tags, links and link labels/tags
GET    /api/autocomplete?kind=tag|folder|title|url&q=
GET    /api/stats   GET /api/users?q= (admin)
```

Impersonation: admins (`ADMIN_EMAILS` or `is_admin`) send `X-Impersonate-Email` (or `-Sub`, `-User-Id`). The UI has an admin-only Users page at `/admin` with user search and a list; selecting a user starts impersonation, with a banner and Exit button shown while active. The account menu links to that page for admins.

## Frontend notes

- Home is only a centered search bar. Focusing it shows recent links, not the full list. Typing searches titles, links, descriptions and tags through `/api/search` (fuzzy, typo tolerant). Enter opens the active result; with no match, Enter offers to add the query.
- Recent rows list every link inside each item, grouped as Most used (3) and Recent (2), with no more. Up and Down move between items, Left and Right choose the link, Enter opens it. Opening any link (palette, card chip, menu) records it through `/api/recent` and increments its access count. MCP has no access to recents.
- URLs are normalized on save: IP addresses and localhost get `http://`, everything else gets `https://`, existing schemes are preserved. This applies to the UI and MCP. The database always stores a scheme.
- Library (`/library`) groups items by folder, with tabs for All, Apps and Links. Each type has its own page size (12, 24, 48, All) and page controls.
- Add sheet: paste link, name it and pick an icon, then optionally set folder, tags and note. Create is available as soon as the link and title exist.
- The icon picker keeps a search button at its leading edge. It expands into a filter field and matching icons animate in.
- Folder and tag fields create the missing value on Enter (or from the Create row), keep it in the field, and add it to the menu. Tags commit as a comma separated token and show a Tag created toast when the backend actually creates one.
- Edit shows links as clear rows with a Primary badge, a trash button, and one Add link trigger that opens an inline URL, label and tags form.
- Cards show icon, title, note, tags and every link with its label and link tag. The star toggles favorite; the menu holds Open, Copy, Edit and Delete.
- Dark is the default theme; the toggle in the top bar switches to light and is remembered in `localStorage`.
- Motion: palette spring and row stagger, active row indicator, card hover lift, staggered card entry, sheet rise, toast slide, reduced-motion support.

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
