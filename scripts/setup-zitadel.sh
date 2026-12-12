#!/usr/bin/env bash
set -euo pipefail
# Local Zitadel bootstrap helper.
# Zitadel does not expose a first-run API without an authenticated admin session,
# so this script waits for Zitadel and prints the exact console steps.
# The browser agent follows these steps (or you can do them by hand).
ZIT=$(grep -o 'http://localhost:8080' .env 2>/dev/null || echo 'http://localhost:8080')
echo "Waiting for Zitadel at $ZIT ..."
for i in $(seq 1 60); do
  if curl -sf "$ZIT/healthz" >/dev/null 2>&1; then echo "Zitadel is up."; break; fi
  sleep 2
done
curl -sf "$ZIT/healthz" >/dev/null && echo "Health OK" || echo "Zitadel not ready yet; check: docker compose logs zitadel"

cat <<'STEPS'

Manual / browser steps (Console):
  1. Open http://localhost:8080/ui/console
     Login: zitadel-admin@zitadel.localhost / Password1!
     (change the initial password when prompted if asked; keep it for local dev)
  2. Create Organization: homelab  (primary domain homelab.local)
  3. In org homelab -> create Project: homepage
  4. In project -> create Application: homepage-web, type OIDC (Confidential / Code + PKCE)
     Redirect URI:  http://localhost:3000/auth/callback
     Also add MCP / Cursor redirect URIs (cursors / browsers):
       http://localhost:3000/oauth/callback
       http://localhost:3080/auth/callback
       http://localhost:3080/oauth/callback
       http://localhost:3001/auth/callback
       cursor://auth/callback  (if client requests it)
     Grant types: authorization_code, refresh_token
     Response types: code
     Scopes: openid, profile, email, offline_access
     ID token lifetime 10m, access token 10m (5m is fine)
  5. Copy client_id + client_secret into .env (OIDC_CLIENT_ID / OIDC_CLIENT_SECRET)
  6. Create user in org homelab:
       loginName: admin@homelab.local   email: admin@homelab.local
       password: Password1!  (set force change OFF for local dev)
       verified email = true, verified phone auto
     Also create a normal user: user@homelab.local / Password1!
  7. In org settings, allow self-registration = false (or true for dev), password policy: min 8 chars, complexity off.
  8. docker compose up app  (app reads .env on start)
STEPS
