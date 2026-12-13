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
| Admin | Email in `ADMIN_EMAILS`, **or** an exact role match in `OIDC_ADMIN_ROLES` (default `admin`) from token claims (`roles`, `groups`, `permissions`, Zitadel project roles) | Everything a user can, plus the `/admin` users page and impersonation. |

Notes:

- Role checks are **exact**. A role substring or a group named `administrator`
  does not grant admin. This is deliberate.
- **Impersonation** (admin only): from `/admin`, pick a user. The banner shows
  who you are acting as; **Exit** ends it. Start/stop are audit-logged with
  actor, target, timestamp and request ID. Non-admins get `403` on
  `/api/users` and impersonation headers from them are ignored.
- `DISABLE_AUTH=true` creates a local dev user and is for smoke tests only.
  It is the only auth bypass. Never enable it in production.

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
