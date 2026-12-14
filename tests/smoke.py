#!/usr/bin/env python3
"""Integration smoke tests against a running linq instance.

Run against an instance started with DISABLE_AUTH=true (dev user), e.g.:

    docker run -d --name linq-smoke --network host \
      -e DISABLE_AUTH=true \
      -e DATABASE_URL=postgres://... linq:local
    python3 tests/smoke.py            # BASE_URL=http://localhost:3000

Set UNAUTH_BASE_URL to also run unauthenticated checks against an
auth-enabled instance (expects 401 on /api/items and /mcp).
"""
import base64
import hashlib
import http.cookiejar
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request
import uuid

BASE = os.environ.get("BASE_URL", "http://localhost:3000").rstrip("/")
UNAUTH = os.environ.get("UNAUTH_BASE_URL", "").rstrip("/")
FAILURES = []


def check(name, cond, detail=""):
    print(f"{'PASS' if cond else 'FAIL'}  {name}  {detail}")
    if not cond:
        FAILURES.append(name)


class Client:
    def __init__(self, base):
        self.base = base
        self.cj = http.cookiejar.CookieJar()
        class NoRedirect(urllib.request.HTTPRedirectHandler):
            def redirect_request(self, req, fp, code, msg, headers, newurl):
                return None
        self.opener = urllib.request.build_opener(
            urllib.request.HTTPCookieProcessor(self.cj),
            NoRedirect(),
            urllib.request.HTTPErrorProcessor(),
        )

    def req(self, method, path, body=None, headers=None, raw=False):
        url = path if path.startswith("http") else self.base + path
        data = None
        hdrs = dict(headers or {})
        if body is not None:
            if isinstance(body, (dict, list)):
                data = json.dumps(body).encode()
                hdrs.setdefault("Content-Type", "application/json")
            elif isinstance(body, str):
                data = body.encode()
            else:
                data = body
        r = urllib.request.Request(url, data=data, method=method, headers=hdrs)
        try:
            with self.opener.open(r, timeout=15) as resp:
                payload = resp.read()
                return resp.status, resp.headers, payload
        except urllib.error.HTTPError as e:
            return e.code, e.headers, e.read()
        except urllib.error.URLError as e:
            return 0, {}, f"url error: {e}".encode()

    def json(self, method, path, body=None, headers=None):
        st, hdrs, payload = self.req(method, path, body, headers)
        try:
            return st, hdrs, json.loads(payload or b"{}")
        except Exception:
            return st, hdrs, {"_raw": payload.decode("utf-8", "replace")}


def pkce():
    verifier = base64.urlsafe_b64encode(os.urandom(32)).rstrip(b"=").decode()
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
    return verifier, challenge


def mcp(c, method, params=None, token=None, rpc_id=1):
    hdrs = {"Content-Type": "application/json"}
    if token:
        hdrs["Authorization"] = f"Bearer {token}"
    body = {"jsonrpc": "2.0", "id": rpc_id, "method": method, "params": params or {}}
    return c.json("POST", "/mcp", body, hdrs)


def main():
    c = Client(BASE)

    st, hdrs, body = c.req("GET", "/healthz")
    check("healthz 200", st == 200, body[:40])
    check("CSP header", "default-src 'self'" in hdrs.get("Content-Security-Policy", ""))
    check("nosniff", hdrs.get("X-Content-Type-Options") == "nosniff")
    check("referrer-policy", hdrs.get("Referrer-Policy") == "strict-origin-when-cross-origin")
    check("x-frame-options DENY", hdrs.get("X-Frame-Options") == "DENY")
    check("permissions-policy", "camera=()" in hdrs.get("Permissions-Policy", ""))
    check("x-request-id present", bool(hdrs.get("X-Request-Id")))

    st, _, _ = c.json("GET", "/readyz")
    check("readyz 200", st == 200)

    # OAuth discovery advertises the bridge AS (DCR + PKCE + consent) for MCP clients
    st, _, prm = c.json("GET", "/.well-known/oauth-protected-resource")
    check("discovery protected-resource names bridge AS", st == 200 and prm.get("authorization_servers") == [BASE], json.dumps(prm)[:160])
    check("discovery resource is /mcp", prm.get("resource") == BASE + "/mcp", str(prm.get("resource")))
    st, _, asm = c.json("GET", "/.well-known/oauth-authorization-server")
    check("discovery AS endpoints are bridge",
          asm.get("issuer") == BASE and asm.get("registration_endpoint") == BASE + "/oauth/register"
          and asm.get("authorization_endpoint") == BASE + "/oauth/authorize" and asm.get("token_endpoint") == BASE + "/oauth/token",
          json.dumps(asm)[:200])

    st, _, metrics = c.req("GET", "/metrics")
    mtext = metrics.decode()
    check("metrics 200", st == 200)
    check("metrics http_requests_total", "http_requests_total{" in mtext)
    check("metrics build_info", "linq_build_info" in mtext)
    check("metrics items_created_total", "items_created_total" in mtext)
    check("metrics duration histogram", "http_request_duration_seconds_bucket" in mtext)
    check("metrics db pool", "db_pool_connections" in mtext)

    # Origin protection (mutating /api with foreign Origin -> 403)
    st, _, _ = c.json("POST", "/api/items", {"title": "evil", "url": "https://evil.example.com"},
                      {"Origin": "https://evil.example.com"})
    check("foreign Origin 403", st == 403, str(st))

    # API: create with IP normalization + folder/tag creation
    folder_name = f"SmokeFolder-{uuid.uuid4().hex[:6]}"
    tag_name = f"smoke-{uuid.uuid4().hex[:6]}"
    st, _, created = c.json("POST", "/api/items/quick", {
        "url": "192.168.99.10:8443/dashboard", "title": "Smoke IP App",
        "folder_name": folder_name, "tags": [tag_name],
    })
    item = created.get("item", {})
    check("quick_create IP item", st in (200, 201) and item, json.dumps(created)[:200])
    links = item.get("links", [])
    check("IP URL normalized to http", bool(links) and links[0]["url"].startswith("http://192.168.99.10:8443/"), str(links[:1]))
    item_id = item.get("id")

    st, _, created2 = c.json("POST", "/api/items/quick", {"url": "smoke-domain.example.com/app", "title": "Smoke Domain"})
    item2 = created2.get("item", {})
    check("domain URL normalized to https",
          bool(item2.get("links")) and item2["links"][0]["url"].startswith("https://smoke-domain.example.com"), str(item2.get("links", [])[:1]))

    st, _, tagresp = c.json("POST", "/api/tags", {"name": f"fresh-{uuid.uuid4().hex[:6]}"})
    check("tag creation reports created=true", st == 200 and tagresp.get("created") is True, json.dumps(tagresp)[:160])

    # Search typo tolerance across fields
    st, _, found = c.json("GET", "/api/search?q=" + urllib.parse.quote("Smok IP Ap"))
    check("typo search finds item", st == 200 and any(r["item"]["id"] == item_id for r in found.get("items", [])), json.dumps(found)[:200])
    check("search default page_size 10", found.get("page_size") == 10, str(found.get("page_size")))
    st, _, found_override = c.json("GET", "/api/search?q=" + urllib.parse.quote("Smok IP Ap") + "&page_size=25")
    check("search page_size override works", st == 200 and found_override.get("page_size") == 25, str(found_override.get("page_size")))

    # Recent grouping: record usages, assert <=3 frequent + <=2 recent and disjoint
    if item_id and links:
        lid = links[0]["id"]
        st, _, _ = c.json("POST", "/api/recent", {"item_id": item_id, "link_id": lid})
        check("record recent", st == 200)
    st, _, rec = c.json("GET", "/api/recent")
    freq = rec.get("frequent", []); recent = rec.get("recent", [])
    check("recent grouping sizes", len(freq) <= 3 and len(recent) <= 2, f"{len(freq)}+{len(recent)}")
    freq_ids = {r["item"]["id"] for r in freq}; rec_ids = {r["item"]["id"] for r in recent}
    check("recent groups disjoint", not (freq_ids & rec_ids))

    # MCP (DISABLE_AUTH dev user)
    st, _, init = mcp(c, "initialize", {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "1"}})
    check("mcp initialize", st == 200 and init.get("result", {}).get("serverInfo", {}).get("name") == "linq", json.dumps(init)[:160])

    st, _, tools = mcp(c, "tools/call", {"name": "quick_create", "arguments": {"url": "10.20.30.40:7000/mcp-quick", "title": "MCP Quick IP"}}, rpc_id=2)
    sc = tools.get("result", {}).get("structuredContent", {})
    mcp_item = sc.get("item", {})
    mcp_links = mcp_item.get("links", [])
    check("mcp quick_create IP normalized", bool(mcp_links) and mcp_links[0]["url"].startswith("http://10.20.30.40:7000/"), json.dumps(sc)[:200])
    mcp_id = mcp_item.get("id")

    st, _, tools = mcp(c, "tools/list", rpc_id=3)
    names = [t["name"] for t in tools.get("result", {}).get("tools", [])]
    check("mcp tools/list has expected tools", "quick_create" in names and "add_link" in names, str(names))
    check("mcp does not expose recents", not any("recent" in n.lower() for n in names), str(names))

    if mcp_id:
        st, _, res = mcp(c, "tools/call", {"name": "search_items", "arguments": {"q": "MCP Quik"}}, rpc_id=4)
        check("mcp search typo", "MCP Quick" in json.dumps(res))
        st, _, res = mcp(c, "tools/call", {"name": "add_link", "arguments": {"id": mcp_id, "url": "backup.example.com/mcp", "label": "backup"}}, rpc_id=5)
        check("mcp add_link https normalized", "https://backup.example.com/mcp" in json.dumps(res), json.dumps(res)[:200])
        st, _, res = mcp(c, "tools/call", {"name": "get_stats", "arguments": {}}, rpc_id=6)
        check("mcp get_stats", "items" in json.dumps(res))

    # OAuth bridge: registration allowlist
    st, _, reg = c.json("POST", "/oauth/register", {"client_name": "Smoke Client", "redirect_uris": ["http://127.0.0.1:54321/callback"], "scope": "openid profile email"})
    check("oauth register loopback allowed", st == 201, f"{st} {json.dumps(reg)[:160]}")
    client_id = reg.get("client_id", ""); client_secret = reg.get("client_secret", "")
    st, _, regbad = c.json("POST", "/oauth/register", {"client_name": "Evil", "redirect_uris": ["https://evil.example.com/callback"]})
    check("oauth register public https rejected", st == 400, f"{st} {json.dumps(regbad)[:160]}")

    token = None
    if client_id:
        verifier, challenge = pkce()
        qs = urllib.parse.urlencode({
            "response_type": "code", "client_id": client_id,
            "redirect_uri": "http://127.0.0.1:54321/callback",
            "scope": "openid profile email", "state": "smoke-state-1",
            "code_challenge": challenge, "code_challenge_method": "S256",
        })
        st, hdrs, body = c.req("GET", f"/oauth/authorize?{qs}")
        html = body.decode("utf-8", "replace")
        check("oauth consent screen shown", st == 200 and "Allow access" in html and "127.0.0.1" in html, html[:160])
        csrf_cookie = next((ck.value for ck in c.cj if "csrf" in ck.name), "")
        check("oauth consent csrf cookie set", bool(csrf_cookie))
        # POST without CSRF -> 403
        bad = urllib.parse.urlencode({"action": "allow", "client_id": client_id, "redirect_uri": "http://127.0.0.1:54321/callback", "scope": "openid profile email", "state": "smoke-state-1", "code_challenge": challenge, "code_challenge_method": "S256", "csrf_token": "wrong"})
        st, _, _ = c.req("POST", "/oauth/authorize", bad, {"Content-Type": "application/x-www-form-urlencoded"})
        check("oauth consent bad CSRF 403", st == 403, str(st))
        # POST allow with CSRF
        good = urllib.parse.urlencode({"action": "allow", "client_id": client_id, "redirect_uri": "http://127.0.0.1:54321/callback", "scope": "openid profile email", "state": "smoke-state-1", "code_challenge": challenge, "code_challenge_method": "S256", "csrf_token": csrf_cookie})
        st, hdrs, _ = c.req("POST", "/oauth/authorize", good, {"Content-Type": "application/x-www-form-urlencoded"})
        loc = hdrs.get("Location", "")
        check("oauth consent allow redirects with code", st in (301, 302, 303) and "code=" in loc and "state=smoke-state-1" in loc, loc[:160])
        code = urllib.parse.parse_qs(urllib.parse.urlparse(loc).query).get("code", [""])[0]
        basic = base64.b64encode(f"{client_id}:{client_secret}".encode()).decode()
        tok_form = urllib.parse.urlencode({"grant_type": "authorization_code", "code": code, "redirect_uri": "http://127.0.0.1:54321/callback", "code_verifier": verifier})
        st, _, tok = c.json("POST", "/oauth/token", tok_form, {"Content-Type": "application/x-www-form-urlencoded", "Authorization": f"Basic {basic}"})
        token = tok.get("access_token", "")
        check("oauth token exchange", st == 200 and bool(token), f"{st} {json.dumps(tok)[:160]}")
        # single-use code
        st2, _, _ = c.json("POST", "/oauth/token", tok_form, {"Content-Type": "application/x-www-form-urlencoded", "Authorization": f"Basic {basic}"})
        check("oauth code single-use", st2 == 400, str(st2))
        rt = tok.get("refresh_token", "")
        if rt:
            rform = urllib.parse.urlencode({"grant_type": "refresh_token", "refresh_token": rt})
            st, _, tok2 = c.json("POST", "/oauth/token", rform, {"Content-Type": "application/x-www-form-urlencoded", "Authorization": f"Basic {basic}"})
            check("oauth refresh token", st == 200 and bool(tok2.get("access_token")), f"{st}")

    if token:
        st, _, init2 = mcp(c, "initialize", {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "1"}}, token=token, rpc_id=9)
        check("mcp with bridge token", st == 200 and init2.get("result", {}).get("serverInfo", {}).get("name") == "linq")

    # Impersonation is off by default; scoped check runs only when enabled and a second user exists.
    st, _, me = c.json("GET", "/api/me")
    can_impersonate = me.get("user", {}).get("can_impersonate") is True
    if can_impersonate:
        print("INFO  impersonation enabled on this instance")
    else:
        check("impersonation default off", st == 200 and me.get("user", {}).get("can_impersonate") is False)
        st_u, _, _ = c.json("GET", "/api/users")
        check("/api/users available to admin when impersonation off", st_u == 200, str(st_u))
    if can_impersonate:
        st, _, users = c.json("GET", "/api/users?q=admin@")
        others = [u for u in users.get("users", []) if u.get("email") and u.get("email") != "dev@localhost"]
        if others:
            tmail = others[0]["email"]
            st, _, scoped = c.json("POST", "/api/items/quick", {"url": "scoped.example.com/app", "title": "Scoped Target Item"}, {"X-Impersonate-Email": tmail})
            scoped_item = scoped.get("item", {})
            check("impersonated create lands in target scope", bool(scoped_item.get("id")))
            if scoped_item.get("id"):
                st2, _, _ = c.json("GET", f"/api/items/{scoped_item['id']}")
                check("item not visible to non-owner (scoped 404)", st2 == 404, str(st2))
                st3, _, got = c.json("GET", f"/api/items/{scoped_item['id']}", None, {"X-Impersonate-Email": tmail})
                check("item visible when impersonating owner", st3 == 200 and got.get("item", {}).get("id") == scoped_item["id"])
                c.json("DELETE", f"/api/items/{scoped_item['id']}", None, {"X-Impersonate-Email": tmail})
        else:
            print("SKIP  scoped impersonation check (no second user in DB)")
    else:
        print("SKIP  scoped impersonation check (impersonation disabled)")

    # Cleanup MCP item
    if mcp_id:
        st, _, res = mcp(c, "tools/call", {"name": "delete_item", "arguments": {"id": mcp_id}}, rpc_id=10)
        check("mcp delete_item", "deleted" in json.dumps(res) or "ok" in json.dumps(res))

    if UNAUTH:
        u = Client(UNAUTH)
        st, _, _ = u.json("GET", "/api/items")
        check("unauth /api/items 401", st == 401, str(st))
        st, hdrs, _ = u.json("POST", "/mcp", {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}})
        check("unauth /mcp 401 + WWW-Authenticate", st == 401 and "Bearer" in hdrs.get("WWW-Authenticate", ""), f"{st} {hdrs.get('WWW-Authenticate')}")

    print()
    if FAILURES:
        print(f"SMOKE FAILED ({len(FAILURES)}): {FAILURES}")
        return 1
    print("SMOKE PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
