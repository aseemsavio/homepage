# Production deployment

Crisp checklist. Full env list: [CONFIGURATION.md](CONFIGURATION.md).

## Shape

```
internet -> TLS reverse proxy (Caddy/nginx/Traefik) -> linq:3000 (127.0.0.1)
                                                        -> Postgres (private network only)
                                                        -> your OIDC provider (any)
```

The image is `scratch`: one static binary plus CA certificates, UID/GID
`10001:10001`, no shell. It runs read-only (`docker-compose.prod.yml` sets
this) and needs no writable filesystem.

## 1. TLS reverse proxy

Terminate TLS in front and forward to `127.0.0.1:3000`. Example Caddyfile:

```
home.example.com {
    reverse_proxy 127.0.0.1:3000
}
```

Your proxy must pass `Host`, `X-Forwarded-For`, `X-Forwarded-Proto: https`.
linq trusts these for origin checks and HSTS; do not
expose the port directly.

## 2. Secrets and required settings

```bash
openssl rand -hex 32    # SESSION_SECRET
```

In production `.env` (or your secret manager):

```ini
APP_ENV=production
PUBLIC_ORIGIN=https://home.example.com
COOKIE_SECURE=true
SESSION_SECRET=<64 hex chars from above>
DATABASE_URL=postgres://linq:<strong-password>@db:5432/linq
OIDC_ISSUER=https://your-idp.example.com
OIDC_CLIENT_ID=...
OIDC_CLIENT_SECRET=...
OIDC_REDIRECT_URI=https://home.example.com/auth/callback
ADMIN_EMAILS=you@example.com
METRICS_TOKEN=<long random, if you scrape /metrics over a network>
```

Startup **fails fast** if `PUBLIC_ORIGIN` is HTTPS and `SESSION_SECRET` is
missing/placeholder/short, or `COOKIE_SECURE=false`. Cookies then use the
`__Host-` prefix with `Secure; HttpOnly; SameSite=Lax`.

Register `https://home.example.com/auth/callback` (and
`https://home.example.com/oauth/callback` if you use the pending-login
bridge flow) in your IdP.

## 3. Run it

```bash
docker compose -f docker-compose.yml -f docker-compose.prod.yml up -d --build
curl https://home.example.com/healthz   # liveness (no DB)
curl https://home.example.com/readyz    # readiness (SELECT 1 against Postgres)
```

Published images: `ghcr.io/aseemsavio/linq` (`linux/amd64`, `linux/arm64`),
built by CI with provenance + SBOM. Or pull your own build; the image size
gate is <= 10 MiB uncompressed (typically ~7.4 MiB).

Container health uses the binary itself, no curl/wget needed:
`HEALTHCHECK CMD ["/linq", "healthcheck"]`, and
`docker exec <container> /linq healthcheck` returns 0/1.
SIGTERM drains in-flight requests and flushes telemetry.

## 4. Postgres: no public port, back up the volume

Compose binds Postgres to `127.0.0.1` only. Keep it that way (or on a
private Docker network with no published port).

Backups: the data lives in the `pgdata` volume. Example nightly dump:

```bash
docker compose exec db pg_dump -U postgres linq | gzip > backup-$(date +%F).sql.gz
# restore:
gunzip -c backup-YYYY-MM-DD.sql.gz | docker compose exec -T db psql -U postgres linq
```

Schema changes are versioned sqlx migrations in `migrations/`
(forward-only, idempotent, applied at startup). Existing volumes from the
pre-migration schema upgrade in place; back up before major upgrades anyway.

### Archive file export and restore

Users can also download their own library from **Settings -> Export** (or via
the API), as `linq-bookmarks.html` (Netscape format for browsers/other bookmark
tools) or `linq-archive.json` (complete item data: folders, links, labels,
tags, read/archive/reading-list state, favorites and timestamps). Archived
items are included by default; uncheck **Include archived items** or pass
`include_archived=false` to omit them. Exports are streamed, so large
libraries do not time out or spike memory, and they are scoped to the
authenticated user. They contain no tokens, sessions, passwords or other
users' data.

To restore a linq JSON archive into the same or another linq account:
**Settings -> Import -> Choose file**, upload the `.json` archive, review
duplicates (choose Skip, Replace, Merge or Import anyway), and start the
import. Folders are recreated by path and items are re-linked to the current
account. The archive is a portable per-user backup, not a replacement for
Postgres disaster recovery: it does not include OAuth clients, sessions or
other server-side data. Keep both a database dump and an occasional archive
download. Archive files contain your bookmark data in plain text, so store
them with the same care as a database dump.

## 5. Metrics scraping

`GET /metrics` (Prometheus text). Per-request series use the matched route,
never raw paths or user ids:

- `http_requests_total{method,route,status}`
- `http_request_errors_total{method,route,class}` (`class` is `4xx` or `5xx`,
  so a per-route error rate needs no status regex join)
- `http_probe_requests_total{route}`: `/healthz`, `/readyz` and `/metrics` are
  counted here only, so probes and scrapes never drown real traffic
- `http_request_duration_seconds{method,route}` (histogram)
- `linq_build_info{version}`, `db_pool_connections{state}`,
  `process_resident_memory_bytes`, `process_cpu_seconds_total`
- `auth_failures_total{reason}`, `mcp_tool_calls_total{tool,status}`,
  `items_created_total`, `items_deleted_total`, `searches_total`,
  `recent_records_total`

Set `METRICS_TOKEN` and scrape with a bearer header if the endpoint is
reachable beyond your scrape network.

## 6. Logs and OTEL

JSON logs by default (`LOG_FORMAT=pretty` locally). There is no per-request
INFO line: volume, latency and status live in the metrics above. Requests that
need a human are logged with the matched route, method, status, latency,
request id (`X-Request-Id`, propagated or generated), trace id and span id:
`WARN` for 4xx (including auth failures) and `ERROR` for 5xx. Secrets are
never logged.

Optional tracing export (disabled when unset):

```ini
OTEL_EXPORTER_OTLP_ENDPOINT=http://otel-collector:4318
OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf   # or grpc
OTEL_SERVICE_NAME=linq
OTEL_TRACES_SAMPLER=parentbased_always_on
```

## 7. Abuse posture

There is no in-process rate limiting: linq is stateless and scales
horizontally, so enforce any rate limits at your edge/reverse proxy.
Mutating `/api` requests with a foreign `Origin` get `403`; absent
`Origin` (non-browser clients) is allowed. CORS headers are returned only to
Bearer-authenticated requests from browser-extension origins, and extension
preflights allow only the methods and headers the Safari extension uses. No
web-origin CORS is granted, and `Origin: null` is rejected.

Link previews are fetched on card hover (desktop pointers only, never on page
load, never on touch) and cached per link, so they are treated as SSRF surface: loopback, RFC1918, IPv6
link-local, CGNAT and cloud metadata addresses are refused, every redirect hop
is re-resolved and pinned to the checked address, responses are capped
(512 KiB HTML, 2 MiB image), requests are timeout-bound, and no cookies are
sent. SVG is refused. The URL never appears in a log line or metric label; the
metric is `previews_total{result}`. `PREVIEW_ALLOW_PRIVATE=true` deliberately
lifts the private-address block for LAN links, so only enable it where every
user is trusted.
