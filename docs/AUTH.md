# Auth: why OIDC, roles, and the MCP bridge

## Why OIDC instead of built-in usernames/passwords

linq deliberately has **no password database**. Login is delegated to an
external OpenID Connect identity provider (IdP), first-class tested with
[Zitadel](https://zitadel.com), but any OIDC provider works by changing
environment variables only.

1. **Security.** Password hashing, breached-password checks, MFA/passkeys,
   lockout, reset and recovery flows are hard to get right. Your IdP already
   does them, is audited for them, and can rotate/patch independently.
   linq stores no passwords, so there is nothing to leak from this app.
2. **Freedom for the hoster.** Run Zitadel locally, or point at Keycloak,
   Authentik, Pocket ID, Google, Microsoft, Auth0, etc. Swap providers by
   editing `OIDC_ISSUER` / `OIDC_CLIENT_ID` / `OIDC_CLIENT_SECRET`. User
   provisioning, groups, and lifecycle stay in the tool you already trust.
3. **One identity everywhere.** The same login works for the web UI (cookie
   session), the REST API and MCP (Bearer access tokens, JWT or opaque via
   userinfo/introspection), and connected MCP clients.

Tokens are validated strictly: signature (JWKS), issuer, expiry, and
**audience** (`OIDC_CLIENT_ID` plus any `OIDC_EXTRA_AUDIENCES`). Email must be
verified (`email_verified`) unless you explicitly set
`OIDC_ALLOW_UNVERIFIED_EMAIL=true`.

## Roles

| Role | How granted | Powers |
|---|---|---|
| User | Any verified OIDC login | Own items, folders, tags, recents. Search, add, edit, delete. |
| Admin | Email in `ADMIN_EMAILS`, **or** an exact role match in `OIDC_ADMIN_ROLES` (default `admin`) from token claims (`roles`, `groups`, `permissions`, Zitadel project roles) | Everything a user can, plus the `/admin` users page and (when `IMPERSONATION_ENABLED=true`) impersonation. |

Notes:

- Role checks are **exact**. A role substring or a group named `administrator`
  does not grant admin. This is deliberate.
- **Impersonation** is opt-in via `IMPERSONATION_ENABLED=true` (default
  `false`). When enabled (admin only): from `/admin`, pick a user. The banner
  shows who you are acting as; **Exit** ends it. Start/stop are audit-logged
  with actor, target, timestamp and request ID. Non-admins get `403` on
  `/api/users` and impersonation headers from them are ignored. When disabled,
  impersonation headers are ignored for everyone, `/api/me` reports
  `can_impersonate: false`, and impersonation controls are hidden. Admins still
  have the `/admin` Users page, user search, and user detail sheets; non-admins
  still get `403` on `/api/users`.
- `DISABLE_AUTH=true` creates a local dev user and is for smoke tests only.
  It is the only auth bypass. Never enable it in production.

## Safari extension tokens

The Safari extension signs in through the same browser login at
`/extension/connect`. `POST /api/extension/connect` (cookie session only)
mints a stateless HS256 JWT signed with `SESSION_SECRET`, bound to
`PUBLIC_ORIGIN` and the authenticated account, with the same lifetime as the
browser session (`SESSION_TTL_HOURS`, default 30 days). Browser-extension
origins are accepted for CORS and mutating requests only when they send a
Bearer token. See
[CONFIGURATION.md](CONFIGURATION.md#safari-extension-tokens) and
[API.md](API.md#safari-extension).

## MCP OAuth bridge (`/oauth/*`)

Discovery (`/.well-known/oauth-protected-resource`) advertises the bridge
(this origin) as the authorization server, so MCP clients such as Cursor
or OpenCode only need the `/mcp` URL: they register dynamically, open your
browser to sign in at the IdP, and show your consent screen. For example,
in OpenCode add `"linq": {"type": "remote", "url": "https://your-host/mcp"}`
and run `/mcps` → linq → sign in. No tokens or client secrets live in
client config; OpenCode stores and refreshes its tokens itself.

1. Client registers dynamically (`POST /oauth/register`). Public
   `http`/`https` redirect URIs are rejected by default; loopback
   (`127.0.0.1`, `localhost`, `[::1]`), `https://localhost`, custom schemes,
   Claude's fixed hosted callback (`https://claude.ai/api/mcp/auth_callback`),
   and explicit `OAUTH_ALLOWED_REDIRECT_ORIGINS` are allowed. A rejected
   redirect is named in the registration error so client-side "can't sign in"
   failures can be traced.
2. `GET /oauth/authorize` requires PKCE. If you are signed in and have not
   consented to this client yet, you get an explicit consent screen showing
   client name, redirect host and scopes. Consent is stored per user+client
   and CSRF-protected. Deny returns `error=access_denied`.
3. Codes are exact-redirect, single-use, short-lived. Tokens are bridge JWTs
   with `aud` set to `PUBLIC_ORIGIN`, plus rotating refresh tokens.

### Supported hosted clients

| Client | How it connects | Redirect handling |
|---|---|---|
| Claude (web, Desktop, iOS, Cowork) | paste `https://your-host/mcp`, sign in | builtin exact URI `https://claude.ai/api/mcp/auth_callback` |
| Cursor, OpenCode, VS Code, other local clients | paste `https://your-host/mcp`, sign in | dynamic registration; loopback or custom scheme |
| Gemini (custom connector) | paste `https://your-host/mcp`, then Client ID + Client secret from the step below | pre-registered confidential client with the exact per-account callback |

Builtin callbacks are **exact matches only**. There are no wildcard hosts or
prefixes, and PKCE is required for every client, confidential or not.

Gemini has no single fixed callback: the URI it shows under **Copy redirect
URI** contains your own Google account id
(`https://oauth-redirect.googleusercontent.com/r/user_bound_custom-mcp-...`)
and differs per account and per MCP host. Guessing a pattern for it would
mean trusting every Google account, so instead register the exact URI it
shows:

```bash
# Local docker compose
docker compose exec app /linq oauth-client add \
  --name "Gemini" \
  --redirect-uri "https://oauth-redirect.googleusercontent.com/r/user_bound_custom-mcp-<yours>"

# Kubernetes
kubectl -n personal exec deploy/linq -- /linq oauth-client add \
  --name "Gemini" \
  --redirect-uri "https://oauth-redirect.googleusercontent.com/r/user_bound_custom-mcp-<yours>"
```

The command prints `client_id` and `client_secret` once (only a SHA-256 hash of
the secret is stored), then paste both into Gemini's **Additional settings** and
click **Next**. Repeat with extra `--redirect-uri` flags if the same client
should accept more than one exact callback, and add `--scope` to narrow scopes.
The command uses `DATABASE_URL` and applies pending migrations like a normal
start, so it needs the same credentials the app already has.

To revoke a pre-registered client, delete its row (this also removes its
pending codes, refresh tokens and consents):

```sql
DELETE FROM oauth_clients WHERE client_id = '<client_id>';
```

No rebuild is needed for any of this: a new hosted client is either dynamic
registration, an exact URI added with `linq oauth-client add`, or an origin in
`OAUTH_ALLOWED_REDIRECT_ORIGINS` when the provider really does use one origin
for all users.
