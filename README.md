# linq

A self-hosted links and bookmarks manager for people who have too many URLs.
One static Rust binary (~7.4 MiB image): React UI, REST API, and an MCP server
for AI clients in the same process. No images, no accounts of its own, no
shared state. **OIDC SSO only.**

![Home palette, dark](docs/assets/home-recents-dark.png)

## Find anything in one pause

Home is a command palette, not a grid of cards. It shows your 3 most used and
2 last used items. Type a word and press Enter to search titles, notes, folders,
tags, labels, link tags and URLs. Typos are fine. The bar glides to the top and
results rise from the bottom, 10 at a time, with a quiet pager. Up/Down move
between results and Enter opens the active one. Search state lives in the URL
(`/?q=term`), so back/forward restores it and opening a result or pressing
Escape returns to a clean main palette. Hovering a result on desktop shows the
same cached, server-fetched page preview as library cards.

Paste a link, IP address, localhost or domain and the bar offers to create it
instead. Enter opens the existing add flow with the URL normalized and the link
field focused; the title is pre-filled from the page title (or hostname as a
fallback) while staying editable. Choose Search instead if you meant to search
the text.

![Search, dark](docs/assets/home-search-dark.png)

Items group many links: direct IP, VPN address, public URL. Each link carries
its own label, icon and tags, one is marked primary, and every URL is
normalized for you (IPs, localhost and IPv6 get `http://`, domains get
`https://`, existing schemes are preserved).

![Library, dark](docs/assets/library-dark.png)

Cards stay quiet: icon, title and one line of context, no chip soup. Click one
to open its primary link; details live under the three-dot menu with the
description, folder, tags, every link and its own tags, and a primary Open. On
desktop, hovering a card shows a small cached
OpenGraph thumbnail of its primary link, fetched by the server (loopback and
private ranges blocked, no third-party request from your browser, nothing
prefetched). Arrow keys move across cards and folder rows, Space opens the
detail sheet, Enter opens the item immediately, Home and End jump to the ends.
Folders start collapsed with just their name and count, except the first one,
and a persistent favorite marker survives without hovering.

![Item detail, dark](docs/assets/detail-dark.png)

## MCP: give your AI client your links

linq ships a Streamable HTTP MCP server at `/mcp`. It is a first-class client
of the same database your UI uses, so an agent can find and change real
bookmarks instead of guessing URLs.

Tools: `list_items`, `search_items`, `get_item`, `create_item`, `quick_create`,
`update_item`, `delete_item`, `add_link`, `list_folders`, `create_folder`,
`list_tags`, `get_stats`.

Authentication is a built-in OAuth 2.1 bridge: no PATs, no API keys in config
files, no tokens to rotate. An unauthenticated call returns `401` plus a
`WWW-Authenticate` pointer to discovery. The client registers dynamically with
PKCE, you sign in at your own IdP, and you approve an explicit consent screen
(client name, redirect host, scopes) before any token exists. Your IdP Bearer
tokens also work directly.

Point any MCP client at your instance:

**Cursor** (`~/.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "linq": { "url": "https://linq.example.com/mcp" }
  }
}
```

**Claude Code**

```bash
claude mcp add --transport http linq https://linq.example.com/mcp
# then run /mcp and sign in
```

**OpenCode** (`opencode.json`)

```json
{
  "mcp": {
    "linq": { "type": "remote", "url": "https://linq.example.com/mcp" }
  }
}
```

Then run `/mcps` and sign in. Use `http://localhost:3000/mcp` for a local
instance. Only if your client cannot do OAuth: put extra redirect origins in
`OAUTH_ALLOWED_REDIRECT_ORIGINS` (loopback and custom schemes are always
allowed). Recents stay UI-only; MCP never sees them.

## Security: OIDC only, by design

linq has **no password database**. There is no signup form, no reset flow, no
hash to leak. Identity is delegated to an OpenID Connect provider you already
trust, and linq only ever holds a session cookie and short-lived tokens.

- No local credentials means no credential store to breach, no password
  spraying surface, no "we hashed it badly in 2019" incident.
- MFA, passkeys, lockout, recovery and joiner/mover/leaver stay in the IdP
  your security team already audits.
- Tokens are validated strictly: JWKS signature, issuer, expiry and audience
  (`OIDC_CLIENT_ID` plus `OIDC_EXTRA_AUDIENCES`). Unverified emails are
  rejected unless you explicitly opt out.
- Sessions are `HttpOnly; SameSite=Lax` cookies with the `__Host-` prefix over
  HTTPS, signed by `SESSION_SECRET`; production startup refuses placeholder
  secrets and `COOKIE_SECURE=false` on an HTTPS origin.
- Two roles: **user** (own data only) and **admin** (via `ADMIN_EMAILS` or an
  exact role from `OIDC_ADMIN_ROLES`). Role matching is exact, never a
  substring. Admin impersonation is opt-in (`IMPERSONATION_ENABLED=true`,
  off by default); when enabled it shows a banner and writes actor, target,
  timestamp and request id to the audit log. Non-admins get `403`.

Tested first-class with Zitadel, which is bundled in `docker-compose.yml`.
Anything standards-compliant works by changing environment variables:
Keycloak, Authentik, Pocket ID, Okta, Entra ID, Auth0, Google. Your users,
your groups, your lifecycle, your IdP. Not ours.

## Everything else that matters

- **Library** with All / Apps / Links / Favorites tabs, collapsible folder
  sections, 12 / 24 / 48 per-type pagination, keyboard navigation and a 390 px
  mobile layout.
- **Three-step add flow**, folder and tag creation inline on Enter, icon
  picker with pinned search.
- **Admin page** at `/admin` with user search and user detail sheets; audited
  impersonation controls appear only when `IMPERSONATION_ENABLED=true` (off by
  default).
- **Dark by default**, light on toggle, reduced-motion respected.
- **Version you can see**: `linq vX.Y.Z` in the account menu and the library
  footer, linking back to this repo. The version is baked in from the release
  tag at image build time, so it matches the container you are running.
- **Ops built in**: JSON logs with request and trace ids (WARN/ERROR only, no
  per-request INFO line), gzip on JSON responses, Prometheus `/metrics` with
  matched-route labels only, optional OTLP tracing, `/healthz`, `/readyz` with a
  real `SELECT 1`, security headers, Origin checks, graceful SIGTERM shutdown,
  `linq healthcheck` probe.
- **Small on purpose**: read-only container as UID 10001, no shell, no
  package manager, no cron, no Redis, no sidecars.

## Quickstart

Docker with Compose is all you need. Zitadel and Postgres are included.

```bash
git clone https://github.com/aseemsavio/linq.git
cd linq
cp .env.example .env
docker compose up -d --build
curl http://localhost:3000/healthz        # ok
```

| URL | What |
|---|---|
| http://localhost:3000 | linq |
| http://localhost:8080/ui/console | Zitadel console |
| `postgres://postgres:postgres@localhost:5432` | Postgres (loopback) |

Then, once, in the Zitadel console (`zitadel-admin@zitadel.localhost` /
`Password1!`, local dev only):

1. Create org `homelab`, project `linq`, OIDC app `linq-web` with response type
   **Code**, PKCE on, grants `authorization_code` + `refresh_token`.
2. Redirect URIs: `http://localhost:3000/auth/callback` and
   `http://localhost:3000/oauth/callback`.
3. Copy client id and secret into `.env` as `OIDC_CLIENT_ID` and
   `OIDC_CLIENT_SECRET`, then `docker compose up -d app`.
4. Create users with a verified email. Put the admin's email in `ADMIN_EMAILS`
   and restart.

Sign in with **Sign in with SSO**. Full walkthrough and other providers:
[docs/AUTH.md](docs/AUTH.md).

## Configuration

Everything is an environment variable. Full reference with notes:
[docs/CONFIGURATION.md](docs/CONFIGURATION.md).

| Variable | Default | Purpose |
|---|---|---|
| `DATABASE_URL` | `postgres://linq:linq@localhost:5432/linq` | Postgres connection string |
| `BIND_ADDR` | `0.0.0.0:3000` | Listen address |
| `PUBLIC_ORIGIN` | `http://localhost:3000` | Canonical external origin. HTTPS enables production guards, secure cookies, HSTS |
| `APP_ENV` | `development` | `production` enforces strict startup checks |
| `DISABLE_AUTH` | `false` | Local smoke tests only. Never in production |
| `OIDC_ISSUER` | none | Browser-facing issuer URL (must equal discovery `iss`) |
| `OIDC_ISSUER_INTERNAL` | none | In-cluster issuer for server-side calls, e.g. `http://zitadel:8080` |
| `OIDC_CLIENT_ID` | none | Client id, also the expected token audience |
| `OIDC_CLIENT_SECRET` | none | Client secret |
| `OIDC_REDIRECT_URI` | `{PUBLIC_ORIGIN}/auth/callback` | Must match the IdP registration |
| `OIDC_SCOPES` | `openid profile email offline_access` | Requested scopes |
| `OIDC_EXTRA_AUDIENCES` | none | Extra accepted audiences, comma separated |
| `OIDC_ADMIN_ROLES` | `admin` | Exact role names granting admin |
| `OIDC_ALLOW_UNVERIFIED_EMAIL` | `false` | Do not enable in production |
| `SESSION_SECRET` | dev placeholder | Signs session cookies and bridge JWTs. `openssl rand -hex 32` |
| `COOKIE_SECURE` | `true` on HTTPS origin | Secure cookie flag |
| `ADMIN_EMAILS` | none | Comma-separated admin emails |
| `OAUTH_ALLOWED_REDIRECT_ORIGINS` | none | Extra MCP client redirect origins |
| `LOG_FORMAT` / `LOG_LEVEL` | `json` / `info` | Logging |
| `LINQ_VERSION` | from the build tag | Version shown in the UI, `/metrics` and MCP. Release images bake it in; set only to override |
| `METRICS_TOKEN` | none | Bearer required for `/metrics` |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | none | Enables OTLP tracing |
| `OTEL_EXPORTER_OTLP_PROTOCOL` | `http/protobuf` | `http/protobuf`, `http/json`, `grpc` |
| `OTEL_SERVICE_NAME` | `linq` | `service.name` |
| `OTEL_RESOURCE_ATTRIBUTES` | none | Extra resource attributes, `k=v` |
| `OTEL_TRACES_SAMPLER` | `parentbased_always_on` | Sampler and `OTEL_TRACES_SAMPLER_ARG` |

### Kubernetes and scaling

linq is stateless. Sessions are signed cookies, tokens are verified against the
IdP, and all state is in Postgres. No sticky sessions, no Redis, no local disk.

- Scale replicas freely behind a Service; `/healthz` and `/readyz` are ready for
  probes. Migrations are forward-only and idempotent, but if you run many
  replicas, apply them once with a Job and stagger pod starts.
- Same Secret in every pod for `SESSION_SECRET`, `OIDC_*` and `DATABASE_URL`.
  Use `OIDC_ISSUER_INTERNAL` for in-cluster IdP URLs.
- No in-process rate limiting by design, so limits are consistent at your
  ingress (nginx, Envoy, Traefik). Body limit 1 MiB, request timeout 30 s.
- Hardware needs are trivial: any 100 m CPU / 128 MiB request will do.

## Production

```bash
docker compose -f docker-compose.yml -f docker-compose.prod.yml up -d --build
```

Put a TLS reverse proxy in front, set `PUBLIC_ORIGIN=https://…`,
`COOKIE_SECURE=true` and a long random `SESSION_SECRET`. Step-by-step:
[docs/PRODUCTION.md](docs/PRODUCTION.md). API reference:
[docs/API.md](docs/API.md). Releases:
`ghcr.io/aseemsavio/linq:latest` for `linux/amd64` and `linux/arm64`.

## Development

```bash
npm --prefix web ci && npm --prefix web run build   # frontend is embedded at compile time
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
docker build -t linq:local .                        # scratch image, ~7.4 MiB
BASE_URL=http://localhost:3001 python3 tests/smoke.py
```

Contributor guidance: [AGENTS.md](AGENTS.md). Design system:
[DESIGN.md](DESIGN.md). License: MIT ([LICENSE](LICENSE)). Security:
[SECURITY.md](SECURITY.md).
