#!/usr/bin/env python3
"""End-to-end check of the OAuth bridge used by MCP clients.

Run against an instance started with DISABLE_AUTH=true (see tests/smoke.py):

    python3 tests/oauth_flow.py            # BASE_URL, defaults http://localhost:3000

It registers a client with Claude's hosted callback, walks consent + PKCE, and
uses the issued bearer token against /mcp. Standard library only.
"""
import base64
import hashlib
import http.cookiejar
import json
import os
import re
import secrets
import sys
import urllib.error
import urllib.parse
import urllib.request

BASE = (sys.argv[1] if len(sys.argv) > 1 else os.environ.get("BASE_URL", "http://localhost:3000")).rstrip("/")
CALLBACK = "https://claude.ai/api/mcp/auth_callback"
FORM = {"Content-Type": "application/x-www-form-urlencoded"}


def check(cond, msg):
    print(("ok   " if cond else "FAIL  ") + msg)
    if not cond:
        sys.exit(1)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


jar = http.cookiejar.CookieJar()
opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))
no_redirect = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar), NoRedirect)


def req(path, data=None, headers=None, follow=True):
    url = path if path.startswith("http") else BASE + path
    body = None
    h = dict(headers or {})
    if data is not None:
        if isinstance(data, dict):
            body = json.dumps(data).encode()
            h.setdefault("Content-Type", "application/json")
        else:
            body = data
    r = urllib.request.Request(url, data=body, headers=h, method="POST" if body else "GET")
    try:
        resp = (opener if follow else no_redirect).open(r)
        return resp.status, resp.headers, resp.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        return e.code, e.headers, e.read().decode("utf-8", "replace")


# 1. Discovery
st, _, body = req("/.well-known/oauth-protected-resource")
meta = json.loads(body)
check(st == 200 and meta["resource"].endswith("/mcp"), "protected resource metadata advertises /mcp")

st, _, body = req("/.well-known/oauth-authorization-server")
as_meta = json.loads(body)
check(st == 200 and as_meta.get("registration_endpoint"), "AS metadata advertises dynamic registration")
check("S256" in as_meta.get("code_challenge_methods_supported", []), "AS metadata advertises S256 PKCE")

# 2. Dynamic registration with Claude's fixed hosted callback
st, _, body = req("/oauth/register", {
    "client_name": "Claude",
    "redirect_uris": [CALLBACK],
    "grant_types": ["authorization_code", "refresh_token"],
    "response_types": ["code"],
    "token_endpoint_auth_method": "client_secret_basic",
})
check(st == 201, f"register Claude callback ({st})")
reg = json.loads(body)
client_id, client_secret = reg["client_id"], reg["client_secret"]

# 3. Other public redirects stay rejected and the error names the URI
st, _, body = req("/oauth/register", {"client_name": "evil", "redirect_uris": ["https://evil.example/cb"]})
check(st == 400, "untrusted https redirect is rejected")
check("https://evil.example/cb" in body, "rejection names the offending redirect")

# 4. Authorize renders consent for the signed-in dev user
verifier = secrets.token_urlsafe(48)
challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
state = secrets.token_urlsafe(16)
query = urllib.parse.urlencode({
    "response_type": "code", "client_id": client_id, "redirect_uri": CALLBACK,
    "scope": "openid profile email", "state": state,
    "code_challenge": challenge, "code_challenge_method": "S256",
})
st, _, html = req("/oauth/authorize?" + query)
check(st == 200 and "Allow access to linq?" in html, "consent page renders")
m = re.search(r'name="csrf_token" value="([^"]+)"', html)
check(bool(m), "consent page carries a CSRF token")

# 5. Consent redirects back to Claude with a code and the original state
form = urllib.parse.urlencode({
    "client_id": client_id, "redirect_uri": CALLBACK, "scope": "openid profile email",
    "state": state, "code_challenge": challenge, "code_challenge_method": "S256",
    "csrf_token": m.group(1), "action": "allow",
}).encode()
st, headers, _ = req("/oauth/authorize", form, FORM, follow=False)
loc = headers.get("Location") or headers.get("location") or ""
check(st in (302, 303) and loc.startswith(CALLBACK + "?"), f"consent redirects to Claude callback ({st})")
params = urllib.parse.parse_qs(urllib.parse.urlparse(loc).query)
check(bool(params.get("code")), "authorization code issued")
check(params.get("state", [""])[0] == state, "state is echoed back")

# 6. Token exchange with client_secret_basic + PKCE
basic = base64.b64encode(f"{client_id}:{client_secret}".encode()).decode()
form = urllib.parse.urlencode({
    "grant_type": "authorization_code", "code": params["code"][0],
    "redirect_uri": CALLBACK, "code_verifier": verifier,
}).encode()
st, _, body = req("/oauth/token", form, {**FORM, "Authorization": "Basic " + basic})
check(st == 200, f"token exchange ({st})")
tokens = json.loads(body)
check(bool(tokens.get("access_token")) and tokens.get("token_type") == "Bearer", "access token issued")

# 7. The bridge token authenticates /mcp
st, _, body = req("/mcp", {"jsonrpc": "2.0", "id": 1, "method": "tools/list"},
                  {"Authorization": "Bearer " + tokens["access_token"]})
check(st == 200 and "list_items" in body, f"token authenticates /mcp ({st})")

print("\nOAuth bridge: end to end OK")
