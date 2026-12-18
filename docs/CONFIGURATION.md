# Configuration reference

All configuration is environment variables. Copy `.env.example` to `.env`
for local development. Values marked **local dev** must never be used in
production. Production startup rejects placeholder `SESSION_SECRET` and
`COOKIE_SECURE=false` on an HTTPS origin.

## Core

| Variable | Default | Purpose |
|---|---|---|
| `DATABASE_URL` | `postgres://linq:linq@localhost:5432/linq` | Postgres connection string |
| `BIND_ADDR` | `0.0.0.0:3000` | Listen address (host:port) |
| `PUBLIC_ORIGIN` | `http://localhost:3000` | Canonical external origin. HTTPS here enables production guards, secure cookies and HSTS |
| `APP_ENV` | `development` | Set `production` to enable strict startup checks even behind proxies |
| `DISABLE_AUTH` | `false` | Local smoke-test bypass only. Never in production |

## OIDC web login

| Variable | Default | Purpose |
|---|---|---|
| `OIDC_ISSUER` | *(none)* | Browser-facing issuer URL (must match discovery `iss`) |
| `OIDC_ISSUER_INTERNAL` | *(none)* | Server-side issuer inside Docker, e.g. `http://zitadel:8080` |
| `OIDC_CLIENT_ID` | *(none)* | OIDC app client id; also the expected token audience |
| `OIDC_CLIENT_SECRET` | *(none)* | OIDC app client secret |
| `OIDC_REDIRECT_URI` | `{PUBLIC_ORIGIN}/auth/callback` | Must match the URI registered in your IdP |
| `OIDC_SCOPES` | `openid profile email offline_access` | Requested scopes |
| `OIDC_EXTRA_AUDIENCES` | *(none)* | Comma-separated extra accepted token audiences |
| `OIDC_ADMIN_ROLES` | `admin` | Comma-separated exact role names granting admin |
| `OIDC_ALLOW_UNVERIFIED_EMAIL` | `false` | Allow logins without `email_verified`. Not recommended |

## Sessions, cookies, admins

| Variable | Default | Purpose |
|---|---|---|
| `SESSION_SECRET` | falls back to `OIDC_CLIENT_SECRET`, then a dev placeholder | Signs session cookies and bridge JWTs. Set a long random value (>= 16 chars, use `openssl rand -hex 32`) in production |
| `SESSION_TTL_HOURS` | `720` (30 days) | Browser session lifetime in hours. Sets session JWT expiration, cookie `Max-Age`, and Safari extension token lifetime. Must be a positive integer; invalid or zero values fail startup |
| `COOKIE_SECURE` | `true` when `PUBLIC_ORIGIN` is HTTPS, else `false` | `Secure` cookie flag. When true, cookies use the `__Host-` prefix. HTTPS + `false` fails startup |
| `ADMIN_EMAILS` | *(none)* | Comma-separated admin emails (case-insensitive) |
| `IMPERSONATION_ENABLED` | `false` | Opt in to admin impersonation (`X-Impersonate-*` headers and the Impersonate controls on the `/admin` Users page). When false it is disabled for everyone and headers are ignored; admins can still see users and basic user details |

Session cookies are always `HttpOnly; SameSite=Lax; Path=/`, with `Max-Age` matching `SESSION_TTL_HOURS` (default 30 days).

### Safari extension tokens

The Safari extension signs in through the browser (`/auth/login`, or the existing
session) and then calls `POST /api/extension/connect` from `/extension/connect`.
That returns a stateless HS256 Bearer JWT signed with `SESSION_SECRET`, scoped
to `PUBLIC_ORIGIN`, with the same lifetime as the browser session
(`SESSION_TTL_HOURS`, default 30 days). Rotating `SESSION_SECRET` invalidates
every outstanding token. Disconnecting in the extension clears its local copy.

## OAuth bridge (MCP clients)

| Variable | Default | Purpose |
|---|---|---|
| `OAUTH_ALLOWED_REDIRECT_ORIGINS` | *(none)* | Comma-separated extra redirect origins (e.g. `https://cursor.example.com`) allowed at dynamic registration. Loopback and custom schemes are always allowed, as is Claude's fixed callback `https://claude.ai/api/mcp/auth_callback`; other public redirects are rejected |
| `PREVIEW_ALLOW_PRIVATE` | `false` | Allow OpenGraph thumbnail and page-title fetches to reach loopback, RFC1918, link-local and cloud metadata addresses, so LAN links can have previews. Leave off on an internet-facing instance: previews fetch user-supplied URLs server-side |

Hosted clients with a per-account callback (Gemini) do not need an env var:
register the exact URI once with `linq oauth-client add` (see
[AUTH.md](AUTH.md#supported-hosted-clients)).

## Observability

| Variable | Default | Purpose |
|---|---|---|
| `LOG_FORMAT` | `json` | `json` for production, `pretty` for local terminals |
| `LINQ_VERSION` | derived at build time | Version shown in the UI, `/metrics` (`linq_build_info`), MCP `serverInfo` and logs. The image bakes it in from the repo tag (`git describe`, so a build of tag `v0.0.4` reports `0.0.4`); the release pipeline passes `--build-arg VERSION=<next tag>` because it tags after building. Set it at runtime only to override, e.g. `LINQ_VERSION={{ .Values.image.tag }}` |
| `LOG_LEVEL` (or `RUST_LOG`) | `info` | tracing filter, e.g. `info,linq=debug` |
| `METRICS_TOKEN` | *(none)* | If set, `/metrics` requires `Authorization: Bearer <token>`. If unset, `/metrics` is open: protect it at your proxy or scrape from a private network |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | *(none)* | Set to enable OTLP export (e.g. `http://collector:4318`). Unset = exporters disabled, logs still carry trace ids |
| `OTEL_EXPORTER_OTLP_PROTOCOL` | `http/protobuf` | `http/protobuf`, `http/json`, or `grpc` |
| `OTEL_SERVICE_NAME` | `linq` | `service.name` resource attribute |
| `OTEL_RESOURCE_ATTRIBUTES` | *(none)* | Extra resource attributes, `k=v,k2=v2` |
| `OTEL_TRACES_SAMPLER` | `parentbased_always_on` | `always_on`, `always_off`, `traceidratio`, `parentbased_traceidratio` (+ `OTEL_TRACES_SAMPLER_ARG` ratio) |

Batch export with W3C trace-context propagation. Spans are created per
request (`http.request`) with method, matched route, status and latency
attributes, and the exported trace id matches the `trace_id` in JSON logs.

## Import and export

| Variable | Default | Purpose |
|---|---|---|
| `IMPORT_MAX_FILE_BYTES` | `26214400` (25 MiB) | Maximum raw import upload size. Clamped between 1 and 100 MiB. Raise your reverse proxy body limit to match if you increase it |
| `IMPORT_MAX_ITEMS` | `20000` | Maximum bookmark rows accepted in one import file (1 to 100000) |
| `IMPORT_RATE_LIMIT_PER_HOUR` | `20` | Maximum import uploads per user per rolling hour (database-backed, works across instances) |
| `METADATA_FETCH_INTERVAL_MS` | `250` | Pause between background metadata fetch jobs (title, description, favicon, preview) for rate limiting. Set to `0` only for local tests |

## Rate limiting

The general API has no in-process request rate limiting, by design. linq is
stateless (sessions are signed cookies, tokens are verified against the IdP),
so instances scale horizontally behind a load balancer with no shared state.
If you need request rate limiting, put it at your edge/reverse proxy, which
can enforce it consistently across instances. Imports additionally have a
per-user, Postgres-backed hourly limit (`IMPORT_RATE_LIMIT_PER_HOUR`) and one
active import per user at a time, so they stay safe across replicas.

Normal JSON API bodies are limited to 1 MiB and requests time out after 30s.
`POST /api/imports` uses `IMPORT_MAX_FILE_BYTES` and a 120s timeout, and export
routes stream without the 30s timeout. If a reverse proxy sits in front, keep
its body limit and read timeout at least as generous as those values.

## UI customization (no env vars)

- **Theme:** dark by default; the top-bar toggle switches to light and is
  remembered in `localStorage` (`theme` key). Respects `prefers-reduced-motion`.
- **Items:** each item has an icon (Lucide set, searchable picker), a color,
  folders (default `Home`), tags, a note, and multiple links, each with its
  own label, icon and tags. First link is Primary.
- **URLs:** IPs, `localhost` and IPv6 get `http://`; everything else gets
  `https://`; existing schemes are preserved. Nothing to configure.

## Zitadel local bootstrap

`ZITADEL_MASTERKEY` in `.env` is a **local dev** value used only by the
bundled Zitadel in `docker-compose.yml`.
