# AGENTS.md

Guidance for coding agents working in this repository.

## Architecture (do not change lightly)

- Single Rust binary (Axum). Serves the embedded React SPA at `/`, REST at
  `/api/*`, MCP Streamable HTTP at `/mcp`, OIDC web auth at `/auth/*`, and an
  OAuth 2.1 bridge for MCP clients at `/oauth/*`.
- Frontend: React + Vite + Lucide in `web/`, embedded with `rust-embed` from
  `web/dist`. Design system: `DESIGN.md` (Spotify-inspired, dark default, no
  images, no em dashes in UI copy). Keep that spirit.
- Database: Postgres 16 with `pg_trgm`. Schema is versioned sqlx migrations in
  `migrations/` (forward-only, idempotent). Never reintroduce ad hoc startup DDL.
- Auth: OIDC only. Cookie session for web, Bearer for API/MCP. No built-in
  passwords, ever. `DISABLE_AUTH=true` is a local dev bypass and must stay the
  only bypass.

## Hard constraints

- Do not break API response shapes or MCP tool names. Additive changes only.
- Home palette: empty focus shows 3 most used + 2 last used; typing searches
  all fields with typo tolerance; Up/Down switch items, Left/Right switch
  links, Enter opens and records usage. MCP must not expose recents.
- URL normalization: IPs/localhost/IPv6 get `http://`, everything else gets
  `https://`, existing schemes preserved. Stored URLs always have a scheme.
- Admin impersonation is admin-only. Non-admins get 403 on `/api/users` and
  cannot impersonate.
- Never log tokens, cookies, passwords or secrets. Metric labels must never
  contain user IDs, emails, or raw paths (use matched routes only).
- No permissive CORS. Security headers and Origin checks in
  `observability_middleware` are load-bearing; do not remove them.

## Local commands

```bash
npm --prefix web ci && npm --prefix web run build   # web/dist is embedded at compile time
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
docker compose up -d --build                        # app :3000, Zitadel :8080, Postgres :5432 (loopback)
curl http://localhost:3000/healthz
```

Smoke test against a `DISABLE_AUTH=true` container (see `tests/smoke.py`):

```bash
docker build -t homepage:local .
python3 tests/smoke.py        # BASE_URL env, defaults http://localhost:3000
```

E2E (Playwright, needs a running instance): `web/e2e/homepage.spec.ts`.
Screenshots: `web/scripts/screenshots.mjs` writes `docs/assets/*.png`.

## Verification bar

Run the full check set before declaring done: unit tests, clippy, smoke
script, Playwright desktop + mobile, image size gate (`docker image inspect`
Size <= 10 MiB), and a real Zitadel login. Fix failures and rerun everything.

## Docs map

- `README.md` quickstart and feature tour
- `docs/CONFIGURATION.md` every environment variable and customization option
- `docs/PRODUCTION.md` TLS proxy, secrets, backups, scraping, OTEL
- `docs/AUTH.md` why OIDC, roles, OAuth bridge consent flow
- `docs/API.md` REST + MCP + endpoints reference
