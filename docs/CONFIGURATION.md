# Configuration reference

All configuration is environment variables. Copy `.env.example` to `.env`
for local development. Values marked **local dev** must never be used in
production. Production startup rejects placeholder `SESSION_SECRET` and
`COOKIE_SECURE=false` on an HTTPS origin.

## Core

| Variable | Default | Purpose |
|---|---|---|
| `DATABASE_URL` | `postgres://homepage:homepage@localhost:5432/homepage` | Postgres connection string |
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
| `COOKIE_SECURE` | `true` when `PUBLIC_ORIGIN` is HTTPS, else `false` | `Secure` cookie flag. When true, cookies use the `__Host-` prefix. HTTPS + `false` fails startup |
| `ADMIN_EMAILS` | *(none)* | Comma-separated admin emails (case-insensitive) |

Session cookies are always `HttpOnly; SameSite=Lax; Path=/`, 24h.

## OAuth bridge (MCP clients)

| Variable | Default | Purpose |
|---|---|---|
| `OAUTH_ALLOWED_REDIRECT_ORIGINS` | *(none)* | Comma-separated extra redirect origins (e.g. `https://cursor.example.com`) allowed at dynamic registration. Loopback and custom schemes are always allowed; other public redirects are rejected |

## Observability

| Variable | Default | Purpose |
|---|---|---|
| `LOG_FORMAT` | `json` | `json` for production, `pretty` for local terminals |
| `LOG_LEVEL` (or `RUST_LOG`) | `info` | tracing filter, e.g. `info,homepage=debug` |
| `METRICS_TOKEN` | *(none)* | If set, `/metrics` requires `Authorization: Bearer <token>`. If unset, `/metrics` is open: protect it at your proxy or scrape from a private network |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | *(none)* | Set to enable OTLP export (e.g. `http://collector:4318`). Unset = exporters disabled, logs still carry trace ids |
| `OTEL_EXPORTER_OTLP_PROTOCOL` | `http/protobuf` | `http/protobuf`, `http/json`, or `grpc` |
| `OTEL_SERVICE_NAME` | `homepage` | `service.name` resource attribute |
| `OTEL_RESOURCE_ATTRIBUTES` | *(none)* | Extra resource attributes, `k=v,k2=v2` |
| `OTEL_TRACES_SAMPLER` | `parentbased_always_on` | `always_on`, `always_off`, `traceidratio`, `parentbased_traceidratio` (+ `OTEL_TRACES_SAMPLER_ARG` ratio) |

Batch export with W3C trace-context propagation. Spans are created per
request (`http.request`) with method, matched route, status and latency
attributes, and the exported trace id matches the `trace_id` in JSON logs.

## Rate limits (per IP, fixed 60s window)

| Variable | Default | Purpose |
|---|---|---|
| `RATE_LIMIT_AUTH_PER_MIN` | `30` | `/auth/*` |
| `RATE_LIMIT_OAUTH_PER_MIN` | `60` | `/oauth/*` |
| `RATE_LIMIT_SEARCH_PER_MIN` | `120` | `/api/search`, `/api/autocomplete` |

Exceeded limits return `429` with `Retry-After`. Client IP comes from
`X-Forwarded-For` (first hop) when present, else the TCP peer: only expose
this behind a proxy that strips/sets `X-Forwarded-For`.

Body limit is 1 MiB and requests time out after 30s.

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
