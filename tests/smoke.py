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
import time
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

    # Safari extension auth: mint a stateless Bearer token with session TTL.
    st, hdrs, ext1 = c.json("POST", "/api/extension/connect")
    ext_token = ext1.get("token", "")
    check("extension connect mints bearer token",
          st == 200 and ext_token.count(".") == 2 and bool(ext1.get("expires_at"))
          and ext1.get("user", {}).get("email") == "dev@localhost",
          json.dumps(ext1)[:200])
    check("extension connect response no-store", hdrs.get("Cache-Control") == "no-store", str(hdrs.get("Cache-Control")))
    claims = {}
    try:
        part = ext_token.split(".")[1]
        claims = json.loads(base64.urlsafe_b64decode(part + "=" * (-len(part) % 4)))
    except Exception:
        pass
    check("extension token claims are origin-bound with session expiry",
          claims.get("iss") == "linq" and claims.get("aud") == BASE
          and bool(claims.get("user_id")) and int(claims.get("exp", 0)) > time.time(),
          json.dumps(claims)[:200])

    # Safari extension CORS: preflight and response headers are extension-only.
    ext_origin = "safari-web-extension://e0b5d7c7-c079-484b-8825-44d261383cb6"
    st, eh, _ = c.req("OPTIONS", "/api/items/quick", headers={
        "Origin": ext_origin,
        "Access-Control-Request-Method": "POST",
        "Access-Control-Request-Headers": "authorization, content-type",
    })
    check("extension preflight 204 with CORS headers",
          st == 204 and eh.get("Access-Control-Allow-Origin") == ext_origin
          and "POST" in eh.get("Access-Control-Allow-Methods", "")
          and "Authorization" in eh.get("Access-Control-Allow-Headers", "")
          and "Origin" in eh.get("Vary", ""),
          f"{st} {eh.get('Access-Control-Allow-Origin')}")
    st, _, _ = c.req("OPTIONS", "/api/items/quick", headers={
        "Origin": ext_origin, "Access-Control-Request-Method": "PUT",
    })
    check("extension preflight rejects unsupported method", st == 403, str(st))
    st, _, _ = c.req("OPTIONS", "/api/items/quick", headers={
        "Origin": ext_origin,
        "Access-Control-Request-Method": "POST",
        "Access-Control-Request-Headers": "authorization, x-evil",
    })
    check("extension preflight rejects unexpected headers", st == 403, str(st))
    st, eh, _ = c.req("OPTIONS", "/api/items/quick", headers={
        "Origin": "https://evil.example.com",
        "Access-Control-Request-Method": "POST",
        "Access-Control-Request-Headers": "authorization, content-type",
    })
    check("web origin preflight receives no CORS grant",
          st != 204 and not eh.get("Access-Control-Allow-Origin"), str(st))
    st, eh, _ = c.json("GET", "/api/autocomplete?kind=tag&q=smoke", headers={
        "Origin": ext_origin, "Authorization": f"Bearer {ext_token}",
    })
    check("extension bearer response exposes CORS for extension origin",
          st == 200 and eh.get("Access-Control-Allow-Origin") == ext_origin,
          f"{st} {eh.get('Access-Control-Allow-Origin')}")
    st, eh, _ = c.json("GET", "/api/autocomplete?kind=tag&q=smoke", headers={"Origin": ext_origin})
    check("extension response without bearer has no CORS grant",
          st == 200 and not eh.get("Access-Control-Allow-Origin"), str(eh.get("Access-Control-Allow-Origin")))
    st, _, _ = c.json("POST", "/api/items",
                      {"title": "ext no bearer", "url": "https://ext-nobearer.example.com"},
                      {"Origin": ext_origin})
    check("extension mutating API requires bearer", st == 403, str(st))
    st, _, _ = c.json("POST", "/api/items",
                      {"title": "null origin", "url": "https://null-origin.example.com"},
                      {"Origin": "null", "Authorization": f"Bearer {ext_token}"})
    check("null origin rejected even with bearer", st == 403, str(st))
    ext_url = f"https://ext-{uuid.uuid4().hex[:6]}.example.com/app"
    st, _, ext_item = c.json("POST", "/api/items/quick",
                             {"url": ext_url, "title": "Extension Smoke"},
                             {"Origin": ext_origin, "Authorization": f"Bearer {ext_token}"})
    check("extension mutating API accepts extension origin with bearer",
          st in (200, 201) and bool(ext_item.get("item")), json.dumps(ext_item)[:160])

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

    # Nested folders: path creation, idempotency, cycle/depth guards, reorder, pin, delete policy
    ftag = uuid.uuid4().hex[:6]
    st, _, fr = c.json("POST", "/api/folders", {"name": f"SmokeTree-{ftag}/Mid/Leaf"})
    leaf = fr.get("folder", {})
    folders_now = fr.get("folders", [])
    root_f = next((f for f in folders_now if f.get("name") == f"SmokeTree-{ftag}" and f.get("parent_id") is None), {})
    mid_f = next((f for f in folders_now if f.get("name") == "Mid" and f.get("parent_id") == root_f.get("id")), {})
    check("folder path creates nested chain", st == 200 and leaf.get("name") == "Leaf" and leaf.get("parent_id") == mid_f.get("id") and mid_f.get("parent_id") == root_f.get("id"), json.dumps(leaf)[:200])
    st, _, fr2 = c.json("POST", "/api/folders", {"name": f"SmokeTree-{ftag}/Mid/Leaf"})
    check("folder path creation is idempotent", st == 200 and fr2.get("folder", {}).get("id") == leaf.get("id"))
    check("existing folders stay at root and gain new fields", bool(root_f.get("id")) and "parent_id" in root_f and "is_pinned" in root_f)
    st, _, cyc = c.json("PATCH", f"/api/folders/{mid_f.get('id')}", {"parent_id": leaf.get("id")})
    check("folder move into descendant rejected", st == 400 and cyc.get("error") == "cycle", json.dumps(cyc))
    st, _, selfp = c.json("PATCH", f"/api/folders/{root_f.get('id')}", {"parent_id": root_f.get("id")})
    check("folder cannot parent itself", st == 400 and selfp.get("error") == "cycle", json.dumps(selfp))
    st, _, deep = c.json("POST", "/api/folders", {"name": "/".join("d" for _ in range(9))})
    check("folder depth limit enforced", st == 400 and deep.get("error") == "depth_exceeded", json.dumps(deep))
    st, _, badf = c.json("POST", "/api/folders", {"name": "bad//path"})
    check("invalid folder path rejected", st == 400 and badf.get("error") == "invalid_name", json.dumps(badf))
    st, _, sib = c.json("POST", "/api/folders", {"name": f"SmokeTree-{ftag}/Alpha"})
    alpha = sib.get("folder", {})
    st, _, patched = c.json("PATCH", f"/api/folders/{alpha.get('id')}", {"name": "Alpha2", "is_pinned": True, "color": "#1ed760", "icon": "star"})
    check("folder rename/pin/color/icon", st == 200 and patched.get("folder", {}).get("name") == "Alpha2" and patched["folder"].get("is_pinned") is True and patched["folder"].get("color") == "#1ed760", json.dumps(patched.get("folder"))[:200])
    st, _, reord = c.json("POST", "/api/folders/reorder", {"parent_id": root_f.get("id"), "ids": [alpha.get("id"), mid_f.get("id")]})
    sibs = sorted([f for f in reord.get("folders", []) if f.get("parent_id") == root_f.get("id")], key=lambda f: f.get("sort_order", 0))
    check("folder reorder persists", st == 200 and [f.get("name") for f in sibs] == ["Alpha2", "Mid"], str([f.get("name") for f in sibs]))
    st, _, badord = c.json("POST", "/api/folders/reorder", {"parent_id": root_f.get("id"), "ids": [alpha.get("id")]})
    check("folder reorder rejects incomplete sibling list", st == 400 and badord.get("error") == "invalid_order", json.dumps(badord))
    st, _, home_list = c.json("GET", "/api/folders")
    home = next((f for f in home_list.get("folders", []) if f.get("is_default")), {})
    st_del, _, _ = c.json("DELETE", f"/api/folders/{home.get('id')}")
    check("Home folder cannot be deleted", st_del == 400, str(st_del))
    st_home, _, _ = c.json("PATCH", f"/api/folders/{home.get('id')}", {"parent_id": root_f.get("id")})
    check("Home folder cannot be moved", st_home == 400, str(st_home))
    # Move existing item into nested folder + bulk move + non-empty delete policy
    st_mv, _, mv = c.json("POST", "/api/items/move", {"item_ids": [item_id], "folder_id": leaf.get("id")})
    check("bulk move items into nested folder", st_mv == 200 and mv.get("moved") == 1 and mv.get("ok") is True, json.dumps(mv))
    st_get, _, moved_item = c.json("GET", f"/api/items/{item_id}")
    check("item reflects moved folder", st_get == 200 and moved_item.get("item", {}).get("folder_id") == leaf.get("id"))
    st_del2, _, d2 = c.json("DELETE", f"/api/folders/{mid_f.get('id')}")
    check("non-empty folder delete blocked", st_del2 == 409 and d2.get("error") == "folder_not_empty", json.dumps(d2))
    st_bad, _, bf = c.json("PATCH", f"/api/items/{item_id}", {"folder_id": str(uuid.uuid4())})
    check("item move to unknown folder rejected", st_bad == 404, json.dumps(bf))
    st_mcpf, _, mres = mcp(c, "tools/call", {"name": "create_folder", "arguments": {"name": f"SmokeMCP-{ftag}/Deep"}}, rpc_id=7)
    scf = mres.get("result", {}).get("structuredContent", {})
    check("mcp create_folder supports path", st_mcpf == 200 and scf.get("folder", {}).get("name") == "Deep" and bool(scf.get("folder", {}).get("parent_id")), json.dumps(scf)[:200])

    # Read-later state: defaults, transitions, filters, search and settings
    rtag = uuid.uuid4().hex[:6]
    rtitle = f"Read Later Smoke {rtag}"
    st, _, rl = c.json("POST", "/api/items/quick", {"url": f"https://readlater-{rtag}.example.com/app", "title": rtitle})
    ritem = rl.get("item", {})
    rid = ritem.get("id")
    check("new item defaults unread + not archived", st in (200, 201) and ritem.get("is_unread") is True and ritem.get("is_archived") is False, json.dumps(ritem)[:200])
    st, _, ri = c.json("POST", "/api/items/quick", {"url": f"https://readlater2-{rtag}.example.com/app", "title": f"Read Override {rtag}", "is_unread": False})
    check("create item accepts unread override", st in (200, 201) and ri.get("item", {}).get("is_unread") is False, json.dumps(ri)[:160])
    override_id = ri.get("item", {}).get("id")
    st, _, upd = c.json("PATCH", f"/api/items/{rid}", {"is_unread": False})
    check("mark item read", st == 200 and upd.get("item", {}).get("is_unread") is False, json.dumps(upd)[:160])
    st, _, unrd = c.json("GET", "/api/items?unread=true")
    check("unread filter excludes read item", st == 200 and all(i["id"] != rid for i in unrd.get("items", [])))
    st, _, listed = c.json("GET", "/api/items?unread=false")
    check("read filter includes read item", st == 200 and any(i["id"] == rid for i in listed.get("items", [])))
    st, _, arch = c.json("PATCH", f"/api/items/{rid}", {"is_archived": True})
    check("archive item", st == 200 and arch.get("item", {}).get("is_archived") is True, json.dumps(arch)[:160])
    st, _, active = c.json("GET", "/api/items")
    check("default list hides archived item", st == 200 and all(i["id"] != rid for i in active.get("items", [])))
    st, _, onlyarch = c.json("GET", "/api/items?archived=true")
    check("archived filter returns archived item", st == 200 and any(i["id"] == rid for i in onlyarch.get("items", [])))
    st, _, sdef = c.json("GET", "/api/search?q=" + urllib.parse.quote(rtitle))
    check("search hides archived by default", st == 200 and all(h["item"]["id"] != rid for h in sdef.get("items", [])))
    st, _, sarch = c.json("GET", "/api/search?q=" + urllib.parse.quote(rtitle) + "&archived=true")
    check("search archived filter finds archived item", st == 200 and any(h["item"]["id"] == rid for h in sarch.get("items", [])), json.dumps(sarch)[:200])
    st, _, sread = c.json("GET", "/api/search?q=" + urllib.parse.quote(rtitle) + "&unread=true&archived=true")
    check("search unread filter excludes read item", st == 200 and all(h["item"]["id"] != rid for h in sread.get("items", [])))
    c.json("PATCH", f"/api/items/{rid}", {"is_unread": True, "is_archived": False})
    st, _, sunrd = c.json("GET", "/api/search?q=" + urllib.parse.quote(rtitle) + "&unread=true")
    check("search unread filter finds unread item", st == 200 and any(h["item"]["id"] == rid for h in sunrd.get("items", [])), json.dumps(sunrd)[:200])
    # Saved reading list is independent from unread state.
    st, _, rladd = c.json("PATCH", f"/api/items/{rid}", {"is_reading_list": True, "is_unread": False})
    check("reading list flag independent from read state", st == 200 and rladd.get("item", {}).get("is_reading_list") is True and rladd.get("item", {}).get("is_unread") is False, json.dumps(rladd)[:160])
    st, _, rllist = c.json("GET", "/api/items?reading_list=true")
    check("reading_list filter returns saved read item", st == 200 and any(i["id"] == rid for i in rllist.get("items", [])), json.dumps(rllist)[:160])
    st, _, rlsearch = c.json("GET", "/api/search?q=" + urllib.parse.quote(rtitle) + "&reading_list=true")
    check("search reading_list filter", st == 200 and any(h["item"]["id"] == rid for h in rlsearch.get("items", [])), json.dumps(rlsearch)[:160])
    st, _, rlrm = c.json("POST", "/api/items/reading-list", {"item_ids": [rid], "enabled": False})
    check("reading-list endpoint removes item", st == 200 and rlrm.get("updated") == 1, json.dumps(rlrm))
    st, _, madd = mcp(c, "tools/call", {"name": "add_to_reading_list", "arguments": {"item_ids": [rid]}}, rpc_id=14)
    check("mcp add_to_reading_list", st == 200 and madd.get("result", {}).get("structuredContent", {}).get("updated") == 1, json.dumps(madd)[:160])
    st, _, mlist = mcp(c, "tools/call", {"name": "list_reading_list", "arguments": {}}, rpc_id=15)
    check("mcp list_reading_list", st == 200 and rid in json.dumps(mlist), json.dumps(mlist)[:160])
    st, _, mrem = mcp(c, "tools/call", {"name": "remove_from_reading_list", "arguments": {"item_ids": [rid]}}, rpc_id=16)
    check("mcp remove_from_reading_list", st == 200 and mrem.get("result", {}).get("structuredContent", {}).get("updated") == 1, json.dumps(mrem)[:160])
    c.json("PATCH", f"/api/items/{rid}", {"is_unread": True})
    st, _, me0 = c.json("GET", "/api/me")
    check("me exposes settings.mark_read_on_open", st == 200 and "mark_read_on_open" in me0.get("user", {}).get("settings", {}), json.dumps(me0)[:160])
    st, _, me1 = c.json("PATCH", "/api/me", {"mark_read_on_open": True})
    check("patch me toggles mark_read_on_open", st == 200 and me1.get("user", {}).get("settings", {}).get("mark_read_on_open") is True, json.dumps(me1)[:160])
    c.json("PATCH", "/api/me", {"mark_read_on_open": False})
    st, _, mrl = mcp(c, "tools/call", {"name": "list_items", "arguments": {"unread": True}}, rpc_id=11)
    mitems = mrl.get("result", {}).get("structuredContent", {}).get("items", [])
    check("mcp list_items unread filter", st == 200 and any(i.get("id") == rid for i in mitems) and all(i.get("is_unread") is True for i in mitems), json.dumps(mrl)[:160])
    st, _, mupd = mcp(c, "tools/call", {"name": "update_item", "arguments": {"id": rid, "is_archived": True}}, rpc_id=12)
    check("mcp update_item archive", st == 200 and mupd.get("result", {}).get("structuredContent", {}).get("item", {}).get("is_archived") is True, json.dumps(mupd)[:160])
    st, _, msrch = mcp(c, "tools/call", {"name": "search_items", "arguments": {"q": rtitle, "archived": True}}, rpc_id=13)
    check("mcp search_items archived filter", st == 200 and rid in json.dumps(msrch), json.dumps(msrch)[:160])
    c.json("DELETE", f"/api/items/{rid}")
    if override_id:
        c.json("DELETE", f"/api/items/{override_id}")

    # Import / export: formats, duplicate review, background commit, streaming exports
    def wait_import(client, import_id, attempts=60):
        last = {}
        for _ in range(attempts):
            stw, _, d = client.json("GET", f"/api/imports/{import_id}")
            if stw != 200:
                return d
            last = d
            if d.get("import", {}).get("status") in ("completed", "failed", "cancelled"):
                return d
            time.sleep(0.25)
        return last

    itag = uuid.uuid4().hex[:6]
    pocket_csv = (
        "title,url,time_added,tags,status\n"
        f'"Read, me",https://pocket-{itag}.invalid/read,1700000000,alpha|{itag},unread\n'
        f"Archived,https://pocket-{itag}.invalid/arch,1700000001,,archive\n"
        f"Bad,not a url,1700000002,,unread\n"
    ).encode()
    st, _, up = c.json("POST", "/api/imports?filename=pocket.csv", pocket_csv, {"Content-Type": "text/csv"})
    check("pocket import staged", st == 201 and up.get("import", {}).get("format") == "pocket_csv", json.dumps(up)[:200])
    pi = up.get("import", {}).get("id")
    st, _, prev = c.json("GET", f"/api/imports/{pi}")
    check("import preview shows rows and row errors",
          st == 200 and prev.get("import", {}).get("total_rows") == 3 and prev.get("import", {}).get("error_count") == 1 and len(prev.get("rows", [])) == 3,
          json.dumps(prev.get("import", {}))[:200])
    st, _, com = c.json("POST", f"/api/imports/{pi}/commit", {"default_duplicate_action": "skip"})
    check("import commit is async", st == 202 and com.get("import", {}).get("status") == "processing", json.dumps(com)[:160])
    done = wait_import(c, pi)
    check("pocket import completes in background", done.get("import", {}).get("status") == "completed" and done.get("import", {}).get("imported_count") == 2, json.dumps(done.get("import", {}))[:200])
    st, _, all_items = c.json("GET", "/api/items")
    pock = [i for i in all_items.get("items", []) if itag in i.get("tags", [])]
    check("pocket import keeps title tags date and unread", len(pock) == 1 and pock[0]["title"] == "Read, me" and pock[0]["is_unread"] is True and pock[0]["created_at"].startswith("2023-11-14"), json.dumps(pock[:1])[:200])
    st, _, arch_items = c.json("GET", "/api/items?archived=true")
    check("pocket archive status preserved", any(f"pocket-{itag}.invalid/arch" in json.dumps(i) for i in arch_items.get("items", [])))
    st, _, errs = c.json("GET", f"/api/imports/{pi}?filter=errors")
    check("import error row reported", st == 200 and len(errs.get("rows", [])) == 1 and errs["rows"][0].get("error"), json.dumps(errs.get("rows", []))[:160])

    # Second upload detects duplicates; override one row to replace, skip the other.
    st, _, dup = c.json("POST", "/api/imports?filename=pocket.csv", pocket_csv, {"Content-Type": "text/csv"})
    dup_id = dup.get("import", {}).get("id")
    check("duplicate import detected before writing", st == 201 and dup.get("import", {}).get("duplicate_count") == 2 and dup.get("import", {}).get("exact_duplicates") == 2, json.dumps(dup.get("import", {}))[:200])
    st, _, drows = c.json("GET", f"/api/imports/{dup_id}?filter=duplicates")
    dup_row = next((r for r in drows.get("rows", []) if r.get("title") == "Read, me"), {})
    st, _, dupcom = c.json("POST", f"/api/imports/{dup_id}/commit", {
        "default_duplicate_action": "skip",
        "decisions": [{"row_id": dup_row.get("id"), "action": "replace"}],
    })
    dup_done = wait_import(c, dup_id)
    check("duplicate actions replace and skip work",
          st == 202 and dup_done.get("import", {}).get("status") == "completed" and dup_done.get("import", {}).get("replaced_count") == 1 and dup_done.get("import", {}).get("skipped_count") == 1,
          json.dumps(dup_done.get("import", {}))[:200])
    st, _, all_items2 = c.json("GET", "/api/items")
    pock2 = [i for i in all_items2.get("items", []) if itag in i.get("tags", [])]
    check("second import does not duplicate item", len(pock2) == 1, str(len(pock2)))

    # Raindrop CSV, Pinboard JSON and Netscape HTML parsing through the API.
    raindrop_csv = (
        "id,title,note,excerpt,url,folder,tags,created,cover,highlights,favorite\n"
        f'1,Rust,"note, here",excerpt,https://rain-{itag}.invalid/x,Design {itag} / Fonts,"rust, books",2024-01-02T03:04:05Z,,,true\n'
    ).encode()
    st, _, rup = c.json("POST", "/api/imports?filename=rain.csv", raindrop_csv, {"Content-Type": "text/csv"})
    ri = rup.get("import", {}).get("id")
    c.json("POST", f"/api/imports/{ri}/commit", {"default_duplicate_action": "skip"})
    rdone = wait_import(c, ri)
    st, _, ritems = c.json("GET", "/api/items")
    ritem = next((i for i in ritems.get("items", []) if f"rain-{itag}" in json.dumps(i)), {})
    check("raindrop import keeps folder tags note favorite",
          rdone.get("import", {}).get("imported_count") == 1 and ritem.get("folder_name") == "Fonts" and "rust" in ritem.get("tags", []) and ritem.get("is_favorite") is True and "note, here" in (ritem.get("description") or ""),
          json.dumps(ritem)[:220])

    pinboard_json = json.dumps([{
        "href": f"https://pin-{itag}.invalid/a", "description": f"Pin Title {itag}", "extended": "Pin notes",
        "time": "2024-03-01T12:30:00Z", "shared": "no", "toread": "yes", "tags": "pin one"
    }]).encode()
    st, _, pup = c.json("POST", "/api/imports?filename=pin.json", pinboard_json, {"Content-Type": "application/json"})
    pbin = pup.get("import", {}).get("id")
    c.json("POST", f"/api/imports/{pbin}/commit", {"default_duplicate_action": "skip"})
    pdone = wait_import(c, pbin)
    st, _, pitems = c.json("GET", "/api/items?unread=true")
    pitem = next((i for i in pitems.get("items", []) if f"pin-{itag}" in json.dumps(i)), {})
    check("pinboard import keeps extended tags and toread",
          pdone.get("import", {}).get("imported_count") == 1 and pitem.get("title") == f"Pin Title {itag}" and pitem.get("description") == "Pin notes" and pitem.get("is_unread") is True and "pin" in pitem.get("tags", []),
          json.dumps(pitem)[:220])

    netscape_html = f"""<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DL><p>
<DT><H3>SmokeNS-{itag}</H3><DL><p>
<DT><A HREF="https://ns-{itag}.invalid/a?x=1&amp;y=2" ADD_DATE="1700000000" TAGS="ns1,ns2">NS &amp; Title</A>
<DD>NS description
</DL><p>
</DL><p>""".encode()
    st, _, hup = c.json("POST", "/api/imports?filename=bookmarks.html", netscape_html, {"Content-Type": "text/html"})
    hid = hup.get("import", {}).get("id")
    c.json("POST", f"/api/imports/{hid}/commit", {"default_duplicate_action": "skip"})
    hdone = wait_import(c, hid)
    st, _, hitems = c.json("GET", "/api/items")
    hitem = next((i for i in hitems.get("items", []) if f"ns-{itag}" in json.dumps(i)), {})
    check("netscape html creates folder item link tags description",
          hdone.get("import", {}).get("imported_count") == 1 and hitem.get("folder_name") == f"SmokeNS-{itag}" and "ns1" in hitem.get("tags", []) and hitem.get("description") == "NS description" and hitem.get("links", [{}])[0].get("url") == f"https://ns-{itag}.invalid/a?x=1&y=2",
          json.dumps(hitem)[:220])

    # Exports: streaming headers, Netscape content and JSON archive shape.
    st, hdrs, nsv = c.req("GET", "/api/export/netscape")
    ns = nsv.decode("utf-8", "replace")
    check("netscape export streams attachment",
          st == 200 and "attachment" in hdrs.get("Content-Disposition", "") and ns.startswith("<!DOCTYPE NETSCAPE-Bookmark-file-1>") and f"https://ns-{itag}.invalid/a?x=1&amp;y=2" in ns and f"SmokeNS-{itag}" in ns and "TAGS=\"ns1,ns2\"" in ns,
          ns[:160])
    st, hdrs, arc_bytes = c.req("GET", "/api/export/archive")
    try:
        arc = json.loads(arc_bytes)
    except Exception:
        arc = {}
    arc_item = next((i for i in arc.get("items", []) if itag in i.get("tags", [])), {})
    check("json archive streams full item data",
          st == 200 and "attachment" in hdrs.get("Content-Disposition", "") and arc.get("format") == "linq-archive" and arc.get("version") == 1 and isinstance(arc.get("folders"), list) and arc_item.get("title") == "Read, me" and arc_item.get("links", [{}])[0].get("url") == f"https://pocket-{itag}.invalid/read" and arc_item.get("is_unread") is True,
          json.dumps(arc_item)[:220])
    check("json archive excludes other library fields", "oidc_sub" not in json.dumps(arc) and "password" not in json.dumps(arc).lower())

    # A JSON archive can be uploaded back; cancel preview to free the active slot.
    st, _, aup = c.json("POST", "/api/imports?filename=linq-archive.json", arc_bytes, {"Content-Type": "application/json"})
    aid = aup.get("import", {}).get("id")
    check("linq archive preview detects duplicates", st == 201 and aup.get("import", {}).get("format") == "linq_json" and aup.get("import", {}).get("duplicate_count", 0) > 0, json.dumps(aup.get("import", {}))[:200])
    st, _, blocked = c.json("POST", "/api/imports?filename=second.json", pocket_csv, {"Content-Type": "text/csv"})
    check("one import per user at a time", st == 409 and blocked.get("error") == "import_in_progress", json.dumps(blocked)[:160])
    st, _, cancelled = c.json("DELETE", f"/api/imports/{aid}")
    check("pending import can be cancelled", st == 200 and cancelled.get("ok") is True, json.dumps(cancelled)[:160])

    # Restore from the JSON archive: delete the unique Pocket item, re-import
    # the archive, skip existing duplicates; exactly the missing item returns.
    if pock:
        c.json("DELETE", f"/api/items/{pock[0]['id']}")
        st, _, rup2 = c.json("POST", "/api/imports?filename=linq-archive.json", arc_bytes, {"Content-Type": "application/json"})
        rid = rup2.get("import", {}).get("id")
        c.json("POST", f"/api/imports/{rid}/commit", {"default_duplicate_action": "skip"})
        rdone2 = wait_import(c, rid)
        st, _, restored_items = c.json("GET", "/api/items")
        restored = [i for i in restored_items.get("items", []) if itag in i.get("tags", [])]
        check("json archive restore recreates deleted item only",
              rdone2.get("import", {}).get("status") == "completed" and rdone2.get("import", {}).get("imported_count") == 1 and len(restored) == 1 and restored[0].get("title") == "Read, me" and restored[0].get("created_at", "").startswith("2023-11-14"),
              json.dumps(rdone2.get("import", {}))[:220])

    # Import uploads are not bound by the normal 1 MiB JSON API body limit.
    big_html = (
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<!--" + ("x" * (1100 * 1024)) + "-->\n"
        f"<DL><p><DT><A HREF=\"https://big-{itag}.invalid/a\">Big {itag}</A></DL><p>"
    ).encode()
    st, _, bigup = c.json("POST", "/api/imports?filename=big.html", big_html, {"Content-Type": "text/html"})
    big_id = bigup.get("import", {}).get("id")
    check("import upload above 1 MiB accepted", st == 201 and bigup.get("import", {}).get("total_rows") == 1, json.dumps(bigup)[:160])
    if big_id:
        c.json("DELETE", f"/api/imports/{big_id}")

    # Unsupported format and empty file fail cleanly.
    st, _, badfmt = c.json("POST", "/api/imports?filename=notes.txt", b"just some notes", {"Content-Type": "text/plain"})
    check("unsupported import format rejected", st == 400 and badfmt.get("error") == "unsupported_format", json.dumps(badfmt)[:160])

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
                st_f, _, other_folders = c.json("GET", "/api/folders", None, {"X-Impersonate-Email": tmail})
                check("other user folders hidden", st_f == 200 and all(f.get("name") != f"SmokeTree-{ftag}" for f in other_folders.get("folders", [])))
                st_fp, _, _ = c.json("PATCH", f"/api/folders/{root_f.get('id')}", {"name": "Hijack"}, {"X-Impersonate-Email": tmail})
                check("folder update scoped to owner", st_fp == 404, str(st_fp))
                st_fd, _, _ = c.json("DELETE", f"/api/folders/{root_f.get('id')}", None, {"X-Impersonate-Email": tmail})
                check("folder delete scoped to owner", st_fd == 404, str(st_fd))
                st_fi, _, _ = c.json("PATCH", f"/api/items/{scoped_item['id']}", {"folder_id": root_f.get("id")}, {"X-Impersonate-Email": tmail})
                check("item move into another user folder rejected", st_fi == 404, str(st_fi))
                st_rso, _, _ = c.json("PATCH", f"/api/items/{item_id}", {"is_unread": False}, {"X-Impersonate-Email": tmail})
                check("read state update scoped to owner", st_rso == 404, str(st_rso))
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
