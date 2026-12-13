# Production deployment

Crisp checklist. Full env list: [CONFIGURATION.md](CONFIGURATION.md).

## Shape

```
internet -> TLS reverse proxy (Caddy/nginx/Traefik) -> homepage:3000 (127.0.0.1)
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
homepage trusts these for origin checks, rate limiting and HSTS; do not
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
DATABASE_URL=postgres://homepage:<strong-password>@db:5432/homepage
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

Published images: `ghcr.io/aseemsavio/homepage` (`linux/amd64`, `linux/arm64`),
built by CI with provenance + SBOM. Or pull your own build; the image size
gate is <= 10 MiB uncompressed (typically ~7.4 MiB).

Container health uses the binary itself, no curl/wget needed:
`HEALTHCHECK CMD ["/homepage", "healthcheck"]`, and
`docker exec <container> /homepage healthcheck` returns 0/1.
SIGTERM drains in-flight requests and flushes telemetry.

## 4. Postgres: no public port, back up the volume

Compose binds Postgres to `127.0.0.1` only. Keep it that way (or on a
private Docker network with no published port).

Backups: the data lives in the `pgdata` volume. Example nightly dump:

```bash
docker compose exec db pg_dump -U postgres homepage | gzip > backup-$(date +%F).sql.gz
# restore:
gunzip -c backup-YYYY-MM-DD.sql.gz | docker compose exec -T db psql -U postgres homepage
```

Schema changes are versioned sqlx migrations in `migrations/`
(forward-only, idempotent, applied at startup). Existing volumes from the
pre-migration schema upgrade in place; back up before major upgrades anyway.

## 5. Metrics scraping

`GET /metrics` (Prometheus text). Per-request series use the matched route,
never raw paths or user ids:

- `http_requests_total{method,route,status}`
- `http_request_duration_seconds{method,route}` (histogram)
- `homepage_build_info{version}`, `db_pool_connections{state}`,
  `process_resident_memory_bytes`, `process_cpu_seconds_total`
- `auth_failures_total{reason}`, `mcp_tool_calls_total{tool,status}`,
  `items_created_total`, `items_deleted_total`, `searches_total`,
  `recent_records_total`

Set `METRICS_TOKEN` and scrape with a bearer header if the endpoint is
reachable beyond your scrape network.

## 6. Logs and OTEL

JSON logs by default (`LOG_FORMAT=pretty` locally). Each request log line
carries timestamp, level, service, version, target, request id
(`X-Request-Id`, propagated or generated), method, matched route, status,
latency, trace id and span id. Secrets are never logged.

Optional tracing export (disabled when unset):

```ini
OTEL_EXPORTER_OTLP_ENDPOINT=http://otel-collector:4318
OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf   # or grpc
OTEL_SERVICE_NAME=homepage
OTEL_TRACES_SAMPLER=parentbased_always_on
```

## 7. Rate limits and abuse posture

Per-IP fixed-window limits return `429` + `Retry-After`:
`RATE_LIMIT_AUTH_PER_MIN` (30), `RATE_LIMIT_OAUTH_PER_MIN` (60),
`RATE_LIMIT_SEARCH_PER_MIN` (120). Mutating `/api` requests with a foreign
`Origin` get `403`; absent `Origin` (non-browser clients) is allowed.
No CORS headers are sent. Tune limits via env, see CONFIGURATION.md.
