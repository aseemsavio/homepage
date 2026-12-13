# linq

[![CI/CD](https://github.com/aseemsavio/linq/actions/workflows/cicd.yml/badge.svg)](https://github.com/aseemsavio/linq/actions/workflows/cicd.yml)

A homelab linq and bookmarks manager in **one static Rust binary**
(~7.4 MiB scratch image). It serves the React UI, a REST API, and an MCP
server for AI clients. No images in the UI: text and Lucide icons only.
Dark by default, light on toggle, mobile responsive.

![Home recents, dark](docs/assets/home-recents-dark.png)

Home is a command palette. Empty focus shows your **3 most used + 2 last
used** items (every link inside each). Typing searches everything with typo
tolerance. Up/Down move between items, Left/Right choose a link, Enter opens
it and records the usage.

![Search, dark](docs/assets/home-search-dark.png)

![Library, dark](docs/assets/library-dark.png)

## Quickstart (Docker, local Zitadel)

You need: Docker with Compose. That is all.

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
| http://localhost:8080/ui/console | Zitadel console (bundled IdP) |
| `postgres://postgres:postgres@localhost:5432` | Postgres (loopback only) |

### 1. Create the OIDC app in Zitadel (one time)

Open the console and sign in as `zitadel-admin@zitadel.localhost` /
`Password1!` (local dev only). Then:

1. Create organization `homelab` (primary domain `homelab.local`).
2. Create project `linq`.
3. Add an OIDC application `linq-web`: response type **Code**, PKCE on,
   grant types `authorization_code` + `refresh_token`.
   Redirect URIs:
   `http://localhost:3000/auth/callback` and
   `http://localhost:3000/oauth/callback`
4. Copy the client id/secret into `.env`
   (`OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`), then `docker compose up -d app`.
5. In org `homelab`, create users with a **verified** email, e.g.
   `admin@homelab.local` and `user@homelab.local`, password `Password1!New`
   (set "change password on first login" off for local convenience).
6. Put the admin's email in `ADMIN_EMAILS` in `.env` and restart the app.

Sign in from the app with **Sign in with SSO**. Full details and alternatives
(any OIDC provider works): [docs/AUTH.md](docs/AUTH.md).

> Data persists in the `pgdata` volume. Schema is versioned sqlx migrations,
> applied automatically at startup.

### No-login smoke mode (local only)

```bash
docker run --rm -p 3001:3000 -e DISABLE_AUTH=true \
  -e DATABASE_URL=postgres://postgres:postgres@localhost:5432/linq linq:local
```

`DISABLE_AUTH=true` gives you a dev user with no IdP. Never use it in
production.

## Releases

Every merge to `master` cuts the next patch release automatically
(`0.0.1`, `0.0.2`, ...; `workflow_dispatch` can bump minor/major). CI builds
`linux/amd64` and `linux/arm64` natively in parallel (no QEMU), smoke-tests the
image, scans it with Trivy, enforces the 10 MiB limit, then publishes
`ghcr.io/aseemsavio/linq:<version>` and `:latest` with a GitHub release whose
summary is generated from the merged pull requests.

```bash
docker pull ghcr.io/aseemsavio/linq:latest
```

## Production

```bash
docker compose -f docker-compose.yml -f docker-compose.prod.yml up -d --build
```

Put a TLS reverse proxy in front, set `PUBLIC_ORIGIN=https://…`,
`COOKIE_SECURE=true` and a long random `SESSION_SECRET` (startup refuses
placeholders). The image runs as UID 10001, read-only, and ships from GHCR
as `ghcr.io/aseemsavio/linq` for `linux/amd64` and `linux/arm64`.
Step-by-step: [docs/PRODUCTION.md](docs/PRODUCTION.md).

## Features

- **Palette home** with recents grouping (3 + 2), full keyboard flow, and
  typo-tolerant search across titles, notes, folders, tags, link URLs,
  labels and link tags.
- **Library** with All/Apps/Links tabs, folder sections, per-type pagination.
- **Items with many links**: primary badge, direct-IP/VPN/public variants,
  each with label, icon and tags. Add/remove links in Edit.
- **Add flow** in three steps (link, name it, details). Folder and tag
  creation on Enter, with a `Tag created` toast. Icon picker with pinned
  search-to-filter button.
- **URL normalization everywhere**: IPs, localhost and IPv6 get `http://`,
  domains get `https://`, existing schemes preserved.
- **Admin page** at `/admin`: user search and impersonation with banner,
  Exit, and audit logging. Non-admins get 403.
- **MCP server** at `/mcp` for Cursor-style clients (see below).
- Dark default with light option, reduced-motion support, 390px mobile layout.

![Add, dark](docs/assets/add-dark.png)

![Edit links, dark](docs/assets/edit-links-dark.png)

![Admin users, dark](docs/assets/admin-users-dark.png)

![Impersonation banner, dark](docs/assets/impersonation-banner-dark.png)

![Home, light](docs/assets/home-recents-light.png)

![Library mobile, dark](docs/assets/library-mobile-dark.png)

## Why OIDC, not built-in accounts?

linq stores **no passwords**. Identity is delegated to your OIDC
provider (bundled Zitadel locally, or Keycloak/Authentik/Google/etc. by
changing env vars). You get MFA/passkeys, lockout and recovery from the IdP,
and freedom to swap providers without touching this app. Roles are simple:
**user** (own data) and **admin** (via `ADMIN_EMAILS` or an exact
`OIDC_ADMIN_ROLES` role; can impersonate, audited). Details:
[docs/AUTH.md](docs/AUTH.md).

## MCP

Point your MCP client at `http://localhost:3000/mcp`. Unauthenticated calls
return 401 with a `WWW-Authenticate` pointer to discovery, which advertises
the built-in OAuth bridge as the authorization server: dynamic client
registration, PKCE, browser login at your IdP, then an explicit consent
screen (client name, redirect host, scopes) before any token is issued.
In OpenCode you just add the URL and sign in via `/mcps` — no tokens in
config. IdP Bearer tokens are also accepted directly.

Tools: `list_items`, `search_items`, `get_item`, `create_item`,
`quick_create`, `update_item`, `delete_item`, `add_link`, `list_folders`,
`create_folder`, `list_tags`, `get_stats`. Recents stay UI-only.

```bash
curl -X POST http://localhost:3000/mcp -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}'
```

## Ops in one paragraph

JSON logs with request/trace ids (`LOG_FORMAT=pretty` locally), Prometheus
`/metrics` with matched-route metrics, optional OTLP tracing
(`OTEL_EXPORTER_OTLP_ENDPOINT`), `/healthz` + `/readyz`, security headers,
Origin checks, graceful SIGTERM
shutdown, and a `linq healthcheck` probe for Docker. Every variable:
[docs/CONFIGURATION.md](docs/CONFIGURATION.md). API reference:
[docs/API.md](docs/API.md).

## Development

```bash
npm --prefix web ci && npm --prefix web run build   # frontend is embedded at compile time
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
docker build -t linq:local .                    # scratch image, ~7.4 MiB
BASE_URL=http://localhost:3001 python3 tests/smoke.py
```

Date/time handling uses the maintained `time` crate. The previously flagged
unmaintained `chrono` dependency was removed entirely (`cargo audit` is clean).

Agent/contributor guidance: [AGENTS.md](AGENTS.md). Design system: [DESIGN.md](DESIGN.md).
License: MIT ([LICENSE](LICENSE)). Security reporting: [SECURITY.md](SECURITY.md).
