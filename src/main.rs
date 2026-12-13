mod api;
mod auth;
mod config;
mod db;
mod mcp;
mod models;

use axum::{
    extract::{Query, State, Request},
    http::{HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router, body::Body,
};
use rust_embed::RustEmbed;
use std::collections::HashMap;
use std::sync::Arc;

use auth::{AppState, AuthUser};
use config::Config;

#[derive(RustEmbed)]
#[folder = "web/dist"]
struct Assets;

fn public_path(path: &str) -> bool {
    if path == "/" || path.starts_with("/assets/") || path == "/favicon.ico" || path == "/healthz" || path == "/robots.txt" { return true; }
    if path.starts_with("/auth/") || path.starts_with("/.well-known/") || path.starts_with("/oauth/") { return true; }
    if path == "/api/healthz" || path == "/api/health" { return true; }
    // static files (js/css/png) - check via Assets existence: treat known extensions as public
    if path.ends_with(".js") || path.ends_with(".css") || path.ends_with(".svg") || path.ends_with(".png") || path.ends_with(".ico") || path.ends_with(".json") || path.ends_with(".woff2") { return true; }
    false
}

async fn auth_middleware(State(state): State<AppState>, req: Request, next: Next) -> Result<Response, Response> {
    let path = req.uri().path().to_string();
    // must clone headers/uri before consuming req for next? Next takes req; clone what we need.
    let headers = req.headers().clone();
    if public_path(&path) {
        return Ok(next.run(req).await);
    }
    // Determine if protected
    let is_mcp = path.starts_with("/mcp");
    let is_api = path.starts_with("/api");
    if !is_api && !is_mcp {
        return Ok(next.run(req).await);
    }
    match authenticate(&state, &headers, path.starts_with("/mcp")).await {
        Ok(user) => {
            let mut req = req;
            req.extensions_mut().insert(user);
            Ok(next.run(req).await)
        }
        Err(resp) => Err(resp),
    }
}

async fn authenticate(state: &AppState, headers: &HeaderMap, is_mcp: bool) -> Result<AuthUser, Response> {
    let cfg = &state.config;
    if cfg.disable_auth {
        // dev user
        let uid: Option<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE oidc_sub='dev-user'").fetch_optional(&state.pool).await.ok().flatten();
        let uid = uid.unwrap_or(uuid::Uuid::nil());
        // ensure dev row exists if nil (db init already did)
        return Ok(AuthUser { user_id: uid, effective_user_id: uid, oidc_sub: "dev-user".into(), email: "dev@localhost".into(), display_name: Some("Dev User".into()), is_admin: true, can_impersonate: true, impersonating: None, via: "dev".into() });
    }
    // 1) Bearer token: try bridge JWT then Zitadel
    if let Some(tok) = auth::get_bearer(headers) {
        // bridge token (HS256 homepage iss)
        if let Ok(decoded) = jsonwebtoken::decode::<serde_json::Value>(&tok, &jsonwebtoken::DecodingKey::from_secret(cfg.session_secret.as_bytes()), &{ let mut v = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256); v.set_issuer(&["homepage"]); v.set_audience(&["homepage", cfg.public_origin.as_str(), "/mcp", cfg.oidc_client_id.as_deref().unwrap_or("")].into_iter().collect::<Vec<_>>()); v.validate_aud = false; v }) {
            let c = &decoded.claims;
            let sub = c.get("sub").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let email = c.get("email").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let user_id: uuid::Uuid = c.get("user_id").and_then(|v| v.as_str()).and_then(|s| s.parse().ok())
                .or_else(|| c.get("uid").and_then(|v| v.as_str()).and_then(|s| s.parse().ok())).unwrap_or(uuid::Uuid::nil());
            let eff = apply_impersonation(state, user_id, &sub, &email, None, headers).await;
            return Ok(eff);
        }
        // Zitadel / generic OIDC access or id token
        if let Some(user) = validate_oidc_token(state, &tok).await {
            let eff = apply_impersonation(state, user.user_id, &user.oidc_sub, &user.email, user.display_name.clone(), headers).await;
            // preserve via bearer
            let mut eff = eff; eff.via = "bearer".into();
            return Ok(eff);
        }
        // invalid bearer -> 401
        return Err(unauthorized(state, true, "invalid token"));
    }
    // 2) Session cookie
    if let Some(token) = auth::get_session_token(headers) {
        if let Some(claims) = auth::parse_session(cfg, &token) {
            let row: Option<(bool, bool)> = sqlx::query_as("SELECT is_admin, can_impersonate FROM users WHERE id=$1").bind(claims.user_id).fetch_optional(&state.pool).await.ok().flatten();
            let (is_admin, can_imp) = row.unwrap_or((false, false));
            let eff = apply_impersonation(state, claims.user_id, &claims.sub, &claims.email, None, headers).await;
            // override admin from row (already in apply? apply recomputes)
            let _ = (is_admin, can_imp);
            let mut eff = eff; eff.via = "cookie".into();
            return Ok(eff);
        }
    }
    Err(unauthorized(state, is_mcp, "unauthorized"))
}

// (is_mcp passed from middleware)

async fn apply_impersonation(state: &AppState, user_id: uuid::Uuid, sub: &str, email: &str, display_name: Option<String>, headers: &HeaderMap) -> AuthUser {
    let cfg = &state.config;
    let row: Option<(bool, bool, Option<String>)> = sqlx::query_as("SELECT is_admin, can_impersonate, display_name FROM users WHERE id=$1").bind(user_id).fetch_optional(&state.pool).await.ok().flatten();
    let (is_admin_db, can_imp_db, disp_db) = row.unwrap_or((false, false, None));
    let is_admin_email = cfg.admin_emails.contains(&email.to_lowercase());
    let is_admin = is_admin_db || is_admin_email;
    let can_imp = can_imp_db || is_admin;
    let display_name = display_name.or(disp_db);
    // check impersonation headers
    let imp_sub = headers.get("x-impersonate-sub").and_then(|v| v.to_str().ok()).map(|s| s.to_string())
        .or_else(|| headers.get("x-impersonate-user").and_then(|v| v.to_str().ok()).map(|s| s.to_string()));
    let imp_email = headers.get("x-impersonate-email").and_then(|v| v.to_str().ok()).map(|s| s.to_string());
    let imp_id = headers.get("x-impersonate-user-id").and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<uuid::Uuid>().ok());
    if can_imp {
        let target: Option<(uuid::Uuid, String)> = if let Some(id) = imp_id {
            sqlx::query_as::<_, (uuid::Uuid, String)>("SELECT id, email FROM users WHERE id=$1").bind(id).fetch_optional(&state.pool).await.ok().flatten()
        } else if let Some(s) = imp_sub {
            sqlx::query_as::<_, (uuid::Uuid, String)>("SELECT id, email FROM users WHERE oidc_sub=$1 OR email=$1").bind(&s).fetch_optional(&state.pool).await.ok().flatten()
        } else if let Some(e) = imp_email {
            sqlx::query_as::<_, (uuid::Uuid, String)>("SELECT id, email FROM users WHERE email=$1").bind(&e).fetch_optional(&state.pool).await.ok().flatten()
        } else { None };
        if let Some((tid, tmail)) = target {
            if tid != user_id {
                eprintln!("[impersonation] {} impersonating {}", email, tmail);
                return AuthUser { user_id, effective_user_id: tid, oidc_sub: sub.to_string(), email: email.to_string(), display_name, is_admin, can_impersonate: can_imp, impersonating: Some(tmail), via: "cookie".into() };
            }
        }
    }
    AuthUser { user_id, effective_user_id: user_id, oidc_sub: sub.to_string(), email: email.to_string(), display_name, is_admin, can_impersonate: can_imp, impersonating: None, via: "cookie".into() }
}

async fn oidc_userinfo(state: &AppState, access_token: &str) -> Option<serde_json::Value> {
    let issuer = state.config.server_issuer()?;
    let issuer_norm = issuer.trim_end_matches('/').to_string();
    let url = format!("{}/oidc/v1/userinfo", issuer_norm);
    let client = reqwest::Client::new();
    let mut req = client.get(&url).bearer_auth(access_token);
    if let Some(h) = state.config.host_override() { req = req.header("host", h); }
    let res = req.send().await.ok()?;
    if res.status().is_success() {
        if let Ok(v) = res.json::<serde_json::Value>().await { return Some(v); }
    }
    // Fallback: introspect (audience-specific tokens may fail userinfo but introspect)
    if let (Some(cid), Some(secret)) = (&state.config.oidc_client_id, &state.config.oidc_client_secret) {
        let iurl = format!("{}/oauth/v2/introspect", issuer_norm);
        let mut ireq = client.post(&iurl).basic_auth(cid, Some(secret)).form(&[("token", access_token)]);
        if let Some(h) = state.config.host_override() { ireq = ireq.header("host", h); }
        let ires = ireq.send().await.ok()?;
        if !ires.status().is_success() { return None; }
        let v = ires.json::<serde_json::Value>().await.ok()?;
        if v.get("active").and_then(|x| x.as_bool()) == Some(true) {
            // Build minimal userinfo from introspection (sub/username)
            let mut info = serde_json::json!({});
            if let Some(sub) = v.get("sub") { info["sub"] = sub.clone(); }
            if let Some(u) = v.get("username") { info["preferred_username"] = u.clone(); }
            return Some(info);
        }
    }
    None
}

fn display_from_claims(c: &auth::OidcClaims) -> Option<String> {
    if let Some(n) = &c.name { if !n.is_empty() { return Some(n.clone()); } }
    let full = [c.given_name.clone(), c.family_name.clone()].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    if !full.is_empty() { return Some(full); }
    c.preferred_username.clone()
}

async fn validate_oidc_token_enriched(state: &AppState, token: &str, access_token: Option<&str>) -> Option<AuthUser> {
    let cfg = &state.config;
    let issuer = cfg.oidc_issuer.clone()?;
    let issuer_norm = issuer.trim_end_matches('/').to_string();
    // Opaque access token path (Zitadel v3 issues opaque): not a JWT -> use userinfo
    let is_jwt = token.split('.').count() == 3;
    if !is_jwt {
        // must be an access token; validate via introspection/userinfo
        let info = oidc_userinfo(state, token).await?;
        let sub = info.get("sub")?.as_str()?.to_string();
        let email = info.get("email").and_then(|v| v.as_str()).unwrap_or(&format!("{}@unknown", sub)).to_string();
        let display = info.get("name").and_then(|v| v.as_str()).map(|s| s.to_string())
            .or_else(|| {
                let g = info.get("given_name").and_then(|v| v.as_str()).unwrap_or("");
                let f = info.get("family_name").and_then(|v| v.as_str()).unwrap_or("");
                let full = format!("{} {}", g, f).trim().to_string();
                if full.is_empty() { None } else { Some(full) }
            })
            .or_else(|| info.get("preferred_username").and_then(|v| v.as_str()).map(|s| s.to_string()));
        let uid = auth::upsert_user(&state.pool, cfg, &sub, &email, display.clone(), info.get("picture").and_then(|v| v.as_str()).map(|s| s.to_string()), false).await;
        let is_admin = cfg.admin_emails.contains(&email.to_lowercase());
        if is_admin { let _ = sqlx::query("UPDATE users SET can_impersonate=true WHERE id=$1").bind(uid).execute(&state.pool).await; }
        return Some(AuthUser { user_id: uid, effective_user_id: uid, oidc_sub: sub, email: email.clone(), display_name: display, is_admin, can_impersonate: is_admin, impersonating: None, via: "bearer".into() });
    }
    let keys = state.jwks().await?;
    if keys.is_empty() { return None; }
    let header = jsonwebtoken::decode_header(token).ok()?;
    let kid = header.kid.clone()?;
    let jwk = keys.iter().find(|k| k.common.key_id.as_deref() == Some(kid.as_str())).or(keys.first())?;
    let key = jsonwebtoken::DecodingKey::from_jwk(jwk).ok()?;
    let mut v = jsonwebtoken::Validation::new(header.alg);
    v.set_issuer(&[issuer_norm.as_str()]);
    v.validate_exp = true;
    v.validate_aud = false;
    let decoded = jsonwebtoken::decode::<auth::OidcClaims>(token, &key, &v).ok()?;
    let c = decoded.claims;
    let mut email = c.email.clone();
    let mut display = display_from_claims(&c);
    let pic = c.picture.clone();
    // Enrich from userinfo if email/name missing (Zitadel may omit email in id_token)
    if email.is_none() || display.is_none() {
        let at = access_token.unwrap_or(token);
        if let Some(info) = oidc_userinfo(state, at).await {
            if email.is_none() { email = info.get("email").and_then(|v| v.as_str()).map(|s| s.to_string()); }
            if display.is_none() { display = info.get("name").and_then(|v| v.as_str()).map(|s| s.to_string()); }
        }
    }
    let email = email.unwrap_or_else(|| format!("{}@unknown", c.sub));
    let can_imp_claim = auth::claims_can_impersonate(&c, &cfg.admin_emails);
    let uid = auth::upsert_user(&state.pool, cfg, &c.sub, &email, display.clone(), pic, can_imp_claim).await;
    // update user can_impersonate if claim says so
    if can_imp_claim { let _ = sqlx::query("UPDATE users SET can_impersonate=true WHERE id=$1").bind(uid).execute(&state.pool).await; }
    Some(AuthUser { user_id: uid, effective_user_id: uid, oidc_sub: c.sub, email: email.clone(), display_name: display, is_admin: cfg.admin_emails.contains(&email.to_lowercase()), can_impersonate: can_imp_claim, impersonating: None, via: "bearer".into() })
}

async fn validate_oidc_token(state: &AppState, token: &str) -> Option<AuthUser> {
    validate_oidc_token_enriched(state, token, None).await
}

fn unauthorized(state: &AppState, is_mcp: bool, msg: &str) -> Response {
    if is_mcp {
        let meta = format!("{}/.well-known/oauth-protected-resource", state.config.public_origin);
        let mut resp = (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"unauthorized","error_description": msg}))).into_response();
        resp.headers_mut().insert("WWW-Authenticate", HeaderValue::from_str(&format!("Bearer resource_metadata=\"{}\"", meta)).unwrap());
        resp.headers_mut().insert("Cache-Control", HeaderValue::from_str("no-store").unwrap());
        resp
    } else {
        (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"unauthorized","error_description": msg}))).into_response()
    }
}

// ---------------- OIDC web flow ----------------
#[derive(serde::Deserialize)]
struct LoginQuery { return_to: Option<String>, redirect: Option<String> }

async fn h_auth_login(State(state): State<AppState>, Query(q): Query<LoginQuery>, headers: HeaderMap) -> impl IntoResponse {
    let cfg = &state.config;
    if cfg.disable_auth { return Redirect::to("/").into_response(); }
    if !cfg.oidc_enabled() {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"OIDC not configured","hint":"set OIDC_ISSUER, OIDC_CLIENT_ID, OIDC_CLIENT_SECRET"}))).into_response();
    }
    // already logged in?
    if let Some(tok) = auth::get_session_token(&headers) {
        if auth::parse_session(cfg, &tok).is_some() {
            let dest = q.return_to.or(q.redirect).unwrap_or_else(|| "/".into());
            let dest = if dest.starts_with('/') { dest } else { "/".into() };
            return Redirect::to(&dest).into_response();
        }
    }
    let issuer = cfg.oidc_issuer.clone().unwrap();
    let issuer_norm = issuer.trim_end_matches('/').to_string();
    let redirect_uri = cfg.effective_redirect_uri();
    // PKCE
    let verifier = rand_str(64);
    let challenge = pkce_challenge(&verifier);
    let state_val = rand_str(32);
    let return_to = q.return_to.or(q.redirect).unwrap_or_else(|| "/".into());
    let return_to = if return_to.starts_with('/') { return_to } else { "/".into() };
    let url = format!("{}/oauth/v2/authorize?client_id={}&response_type=code&scope={}&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256&prompt=login",
        issuer_norm,
        urlencoding(&cfg.oidc_client_id.clone().unwrap()),
        urlencoding(&cfg.oidc_scopes),
        urlencoding(&redirect_uri),
        urlencoding(&state_val),
        urlencoding(&challenge),
    );
    let mut resp = Redirect::to(&url).into_response();
    // cookies for verifier/state/return
    for (k, v) in [("homepage_pkce", verifier), ("homepage_state", state_val), ("homepage_return", return_to)] {
        let mut c = cookie::Cookie::new(k, v);
        c.set_path("/"); c.set_http_only(true); c.set_same_site(cookie::SameSite::Lax);
        if cfg.cookie_secure { c.set_secure(true); }
        c.set_max_age(cookie::time::Duration::minutes(10));
        resp.headers_mut().append("Set-Cookie", HeaderValue::from_str(&c.to_string()).unwrap());
    }
    resp
}

#[derive(serde::Deserialize)]
struct CallbackQuery { code: Option<String>, state: Option<String>, error: Option<String>, error_description: Option<String> }

async fn h_auth_callback(State(state): State<AppState>, Query(q): Query<CallbackQuery>, headers: HeaderMap) -> impl IntoResponse {
    let cfg = &state.config;
    if cfg.disable_auth { return Redirect::to("/").into_response(); }
    if let Some(e) = q.error {
        return (StatusCode::BAD_REQUEST, format!("OIDC error: {} {}", e, q.error_description.unwrap_or_default())).into_response();
    }
    let code = match q.code { Some(c) => c, None => return (StatusCode::BAD_REQUEST, "missing code").into_response() };
    // cookies
    let cookies = parse_cookies(&headers);
    let verifier = cookies.get("homepage_pkce").cloned().unwrap_or_default();
    let expected_state = cookies.get("homepage_state").cloned().unwrap_or_default();
    if !expected_state.is_empty() && Some(expected_state.clone()) != q.state {
        // allow mismatch with warning (some providers)
        eprintln!("[oidc] state mismatch (expected {}, got {:?})", expected_state, q.state);
    }
    let return_to = cookies.get("homepage_return").cloned().unwrap_or_else(|| "/".into());
    let return_to = if return_to.starts_with('/') { return_to } else { "/".into() };
    let issuer = cfg.server_issuer().unwrap_or_default();
    let issuer_norm = issuer.trim_end_matches('/').to_string();
    let token_url = format!("{}/oauth/v2/token", issuer_norm);
    let client = reqwest::Client::new();
    let mut treq = client.post(&token_url)
        .basic_auth(cfg.oidc_client_id.clone().unwrap_or_default(), Some(cfg.oidc_client_secret.clone().unwrap_or_default()))
        .form(&[("grant_type","authorization_code"), ("code", &code), ("redirect_uri", &cfg.effective_redirect_uri()), ("code_verifier", &verifier)]);
    if let Some(h) = cfg.host_override() { treq = treq.header("host", h); }
    let res = treq.send().await;
    let tjson: serde_json::Value = match res {
        Ok(r) => match r.json().await { Ok(v) => v, Err(_) => return (StatusCode::BAD_GATEWAY, "token json parse failed").into_response() },
        Err(e) => return (StatusCode::BAD_GATEWAY, format!("token request failed: {}", e)).into_response(),
    };
    if tjson.get("error").is_some() {
        return (StatusCode::BAD_GATEWAY, tjson.to_string()).into_response();
    }
    let id_token = tjson.get("id_token").and_then(|v| v.as_str()).unwrap_or("");
    let access_token = tjson.get("access_token").and_then(|v| v.as_str());
    let user = validate_oidc_token_enriched(&state, id_token, access_token).await;
    let user = match user {
        Some(u) => u,
        None => {
            // try unverified decode as fallback (dev Zitadel without keys? should not happen)
            return (StatusCode::UNAUTHORIZED, "id_token validation failed").into_response();
        }
    };
    let sess = auth::issue_session(cfg, user.user_id, &user.oidc_sub, &user.email);
    let mut resp = Redirect::to(&return_to).into_response();
    resp.headers_mut().append("Set-Cookie", HeaderValue::from_str(&auth::session_cookie(cfg, &sess)).unwrap());
    // clear pkce cookies
    for k in ["homepage_pkce","homepage_state","homepage_return"] {
        let mut c = cookie::Cookie::new(k, "");
        c.set_path("/"); c.set_http_only(true); c.set_max_age(cookie::time::Duration::seconds(0));
        resp.headers_mut().append("Set-Cookie", HeaderValue::from_str(&c.to_string()).unwrap());
    }
    resp
}

async fn h_auth_logout(State(state): State<AppState>) -> impl IntoResponse {
    let cfg = &state.config;
    let mut resp = Redirect::to("/").into_response();
    resp.headers_mut().append("Set-Cookie", HeaderValue::from_str(&auth::clear_cookie(cfg)).unwrap());
    if cfg.oidc_enabled() {
        let issuer = cfg.oidc_issuer.clone().unwrap();
        let issuer_norm = issuer.trim_end_matches('/').to_string();
        // try end_session (best effort redirect); client-side callers can use this URL
        // We redirect to "/" and let user hit Zitadel logout separately? Use redirect to end_session.
        // To avoid breaking local flow (Zitadel logout page), do end_session with post_logout_redirect_uri
        let url = format!("{}/oidc/v1/end_session?post_logout_redirect_uri={}&id_token_hint=",
            issuer_norm, urlencoding(&format!("{}/", cfg.public_origin)));
        // Keep session clear cookie but also redirect to Zitadel logout: we already have resp for "/";
        // override Location to logout url while preserving cookie.
        resp.headers_mut().insert("Location", HeaderValue::from_str(&url).unwrap());
    }
    resp
}

// ---------------- OAuth bridge for MCP (Cursor etc) ----------------
#[derive(serde::Deserialize)]
struct AuthorizeQuery { response_type: Option<String>, client_id: Option<String>, redirect_uri: Option<String>, scope: Option<String>, state: Option<String>, code_challenge: Option<String>, code_challenge_method: Option<String> }

async fn h_oauth_register(State(state): State<AppState>, Json(body): Json<serde_json::Value>) -> impl IntoResponse {
    let redirect_uris: Vec<String> = body.get("redirect_uris").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
    if redirect_uris.is_empty() { return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_request","error_description":"redirect_uris required"}))).into_response(); }
    for u in &redirect_uris {
        if !(u.starts_with("http://") || u.starts_with("https://") || u.contains("://")) { return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_redirect_uri"}))).into_response(); }
    }
    let client_id = uuid::Uuid::new_v4().to_string();
    let secret = rand_str(48);
    let hash = sha256_hex(&secret);
    let scope = body.get("scope").and_then(|v| v.as_str()).unwrap_or("openid profile email").to_string();
    let client_name = body.get("client_name").and_then(|v| v.as_str()).map(|s| s.to_string());
    let grant_types: Vec<String> = body.get("grant_types").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_else(|| vec!["authorization_code".into(), "refresh_token".into()]);
    let response_types: Vec<String> = body.get("response_types").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_else(|| vec!["code".into()]);
    let r = sqlx::query("INSERT INTO oauth_clients (client_id, client_secret_hash, client_name, redirect_uris, grant_types, response_types, scope) VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(&client_id).bind(&hash).bind(client_name.as_deref()).bind(&redirect_uris).bind(&grant_types).bind(&response_types).bind(&scope).execute(&state.pool).await;
    if let Err(e) = r { return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error": e.to_string()}))).into_response(); }
    let resp = serde_json::json!({
        "client_id": client_id, "client_secret": secret, "redirect_uris": redirect_uris,
        "grant_types": grant_types, "response_types": response_types, "scope": scope,
        "token_endpoint_auth_method": "client_secret_basic", "client_name": client_name, "created_at": chrono::Utc::now().timestamp()
    });
    (StatusCode::CREATED, Json(resp)).into_response()
}

async fn h_oauth_authorize(State(state): State<AppState>, Query(q): Query<AuthorizeQuery>, headers: HeaderMap) -> impl IntoResponse {
    let client_id = match q.client_id { Some(c) => c, None => return (StatusCode::BAD_REQUEST, "client_id required").into_response() };
    let redirect_uri = match q.redirect_uri { Some(r) => r, None => return (StatusCode::BAD_REQUEST, "redirect_uri required").into_response() };
    if q.response_type.as_deref() != Some("code") { return (StatusCode::BAD_REQUEST, "response_type must be code").into_response(); }
    let row: Option<(Vec<String>, String)> = sqlx::query_as("SELECT redirect_uris, scope FROM oauth_clients WHERE client_id=$1").bind(&client_id).fetch_optional(&state.pool).await.ok().flatten();
    let (uris, default_scope) = match row { Some(r) => r, None => return (StatusCode::BAD_REQUEST, "unknown client_id").into_response() };
    if !uris.contains(&redirect_uri) { return (StatusCode::BAD_REQUEST, format!("redirect_uri not registered: allowed {:?}", uris)).into_response(); }
    let scope = q.scope.clone().unwrap_or(default_scope);
    // if session present -> approve directly
    let cfg = &state.config;
    let session_user: Option<(uuid::Uuid, String, String)> = if cfg.disable_auth {
        let uid: Option<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE oidc_sub='dev-user'").fetch_optional(&state.pool).await.ok().flatten();
        uid.map(|u| (u, "dev-user".into(), "dev@localhost".into()))
    } else if let Some(tok) = auth::get_session_token(&headers) {
        auth::parse_session(cfg, &tok).map(|c| (c.user_id, c.sub, c.email))
    } else { None };
    if let Some((uid, sub, _email)) = session_user {
        let code = rand_str(48);
        let _ = sqlx::query("INSERT INTO oauth_codes (code, client_id, redirect_uri, scope, code_challenge, code_challenge_method, user_id, oidc_sub) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(&code).bind(&client_id).bind(&redirect_uri).bind(&scope).bind(q.code_challenge.as_deref()).bind(q.code_challenge_method.as_deref()).bind(uid).bind(&sub).execute(&state.pool).await;
        let sep = if redirect_uri.contains('?') { "&" } else { "?" };
        let mut url = format!("{}{}code={}", redirect_uri, sep, urlencoding(&code));
        if let Some(s) = q.state { url.push_str(&format!("&state={}", urlencoding(&s))); }
        return Redirect::to(&url).into_response();
    }
    // no session -> store pending and redirect to login with return_to=authorize url
    let pending_id = uuid::Uuid::new_v4();
    let _ = sqlx::query("INSERT INTO oauth_pending (id, client_id, redirect_uri, scope, code_challenge, code_challenge_method, state, zitadel_state) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(pending_id).bind(&client_id).bind(&redirect_uri).bind(&scope).bind(q.code_challenge.as_deref()).bind(q.code_challenge_method.as_deref()).bind(q.state.as_deref()).bind(pending_id.to_string()).execute(&state.pool).await;
    // build return_to (authorize URL again) and also pending callback? Simpler: after login, user is redirected back to authorize URL which will now have session and issue code.
    let mut ret = format!("/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}", urlencoding(&client_id), urlencoding(&redirect_uri), urlencoding(&scope));
    if let Some(s) = &q.state { ret.push_str(&format!("&state={}", urlencoding(s))); }
    if let Some(c) = &q.code_challenge { ret.push_str(&format!("&code_challenge={}", urlencoding(c))); }
    if let Some(m) = &q.code_challenge_method { ret.push_str(&format!("&code_challenge_method={}", urlencoding(m))); }
    Redirect::to(&format!("/auth/login?return_to={}", urlencoding(&ret))).into_response()
}

#[derive(serde::Deserialize)]
struct OAuthCallbackQuery { code: Option<String>, state: Option<String>, error: Option<String>, error_description: Option<String> }
async fn h_oauth_callback(State(state): State<AppState>, Query(q): Query<OAuthCallbackQuery>, headers: HeaderMap) -> impl IntoResponse {
    // This is used if we route Zitadel directly to pending flow. For now, support: if ?pending handled via session, redirect to client.
    // Flow: Zitadel redirects to /oauth/callback?code=...&state=<pending_id>. Exchange, then issue code to client.
    // If no pending (e.g. direct), just redirect to login.
    let cfg = &state.config;
    if let Some(e) = q.error { return (StatusCode::BAD_REQUEST, format!("oidc error {} {}", e, q.error_description.unwrap_or_default())).into_response(); }
    let pending_state = q.state.unwrap_or_default();
    let pending_id: Option<uuid::Uuid> = pending_state.parse().ok();
    if !cfg.oidc_enabled() { return (StatusCode::SERVICE_UNAVAILABLE, "OIDC not configured").into_response(); }
    // load pending row
    let pending_row: Option<(String, String, Option<String>, Option<String>, Option<String>, Option<String>)> = match pending_id {
        Some(pid) => sqlx::query_as("SELECT client_id, redirect_uri, scope, code_challenge, code_challenge_method, state FROM oauth_pending WHERE id=$1 AND consumed=false AND expires_at > now()").bind(pid).fetch_optional(&state.pool).await.ok().flatten(),
        None => None,
    };
    let (client_id, redirect_uri, _scope, _cc, _ccm, client_state) = match pending_row {
        Some(r) => r,
        None => return Redirect::to("/auth/login").into_response(),
    };
    let code = match q.code { Some(c) => c, None => return (StatusCode::BAD_REQUEST, "missing code").into_response() };
    // exchange with Zitadel (verifier stored during login? For pending flow we use homepage_pkce cookie from login step? Use empty verifier only if PKCE not required by Zitadel client (needs PKCE?). Our Zitadel client uses S256, so verifier cookie from initial login is needed – but pending flow already completed login, so pkce cookie may be cleared. This path is best-effort; primary path is session auto-approve which does not need Zitadel exchange.
    let cookies = parse_cookies(&headers);
    let verifier = cookies.get("homepage_pkce").cloned().unwrap_or_default();
    let issuer = cfg.server_issuer().unwrap_or_default();
    let issuer_norm = issuer.trim_end_matches('/').to_string();
    let token_url = format!("{}/oauth/v2/token", issuer_norm);
    let client = reqwest::Client::new();
    let mut treq = client.post(&token_url).basic_auth(cfg.oidc_client_id.clone().unwrap_or_default(), Some(cfg.oidc_client_secret.clone().unwrap_or_default()))
        .form(&[("grant_type","authorization_code"), ("code", &code), ("redirect_uri", &cfg.effective_redirect_uri()), ("code_verifier", &verifier)]);
    if let Some(h) = cfg.host_override() { treq = treq.header("host", h); }
    let res = treq.send().await;
    let tjson: serde_json::Value = match res { Ok(r) => match r.json().await { Ok(v) => v, Err(_) => return (StatusCode::BAD_GATEWAY, "token parse failed").into_response() }, Err(e) => return (StatusCode::BAD_GATEWAY, format!("token failed {}", e)).into_response() };
    if tjson.get("error").is_some() { return (StatusCode::BAD_GATEWAY, tjson.to_string()).into_response(); }
    let id_token = tjson.get("id_token").and_then(|v| v.as_str()).unwrap_or("");
    let access_token = tjson.get("access_token").and_then(|v| v.as_str());
    let user = validate_oidc_token_enriched(&state, id_token, access_token).await;
    let user = match user { Some(u) => u, None => return (StatusCode::UNAUTHORIZED, "invalid id_token").into_response() };
    let our_code = rand_str(48);
    let _ = sqlx::query("INSERT INTO oauth_codes (code, client_id, redirect_uri, scope, user_id, oidc_sub) VALUES ($1,$2,$3,$4,$5,$6)").bind(&our_code).bind(&client_id).bind(&redirect_uri).bind(_scope).bind(user.user_id).bind(&user.oidc_sub).execute(&state.pool).await;
    let sep = if redirect_uri.contains('?') { "&" } else { "?" };
    let mut url = format!("{}{}code={}", redirect_uri, sep, urlencoding(&our_code));
    if let Some(s) = client_state { url.push_str(&format!("&state={}", urlencoding(&s))); }
    Redirect::to(&url).into_response()
}

#[derive(serde::Deserialize)]
struct TokenForm { grant_type: String, code: Option<String>, redirect_uri: Option<String>, code_verifier: Option<String>, refresh_token: Option<String>, client_id: Option<String>, client_secret: Option<String>, scope: Option<String> }

async fn h_oauth_token(State(state): State<AppState>, headers: HeaderMap, body: String) -> impl IntoResponse {
    // parse form manually (no extractor to keep body string for basic auth handling)
    let form: HashMap<String, String> = serde_urlencoded::from_str(&body).unwrap_or_default();
    let grant_type = form.get("grant_type").cloned().unwrap_or_default();
    // client auth: basic or form
    let (client_id, client_secret) = client_auth(&headers, &form);
    let client_id = match client_id { Some(c) => c, None => return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"invalid_client","error_description":"client auth required"}))).into_response() };
    let secret = client_secret.unwrap_or_default();
    let row: Option<String> = sqlx::query_scalar("SELECT client_secret_hash FROM oauth_clients WHERE client_id=$1").bind(&client_id).fetch_optional(&state.pool).await.ok().flatten();
    let expected = match row { Some(h) => h, None => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_client"}))).into_response() };
    if sha256_hex(&secret) != expected { return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"invalid_client","error_description":"bad secret"}))).into_response(); }
    match grant_type.as_str() {
        "authorization_code" => {
            let code = match form.get("code") { Some(c) => c.clone(), None => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_request"}))).into_response() };
            let redirect_uri = form.get("redirect_uri").cloned().unwrap_or_default();
            let verifier = form.get("code_verifier").cloned();
            let crow: Option<(String, String, String, Option<String>, Option<String>, uuid::Uuid, String, bool)> = sqlx::query_as("SELECT client_id, redirect_uri, scope, code_challenge, code_challenge_method, user_id, oidc_sub, consumed FROM oauth_codes WHERE code=$1").bind(&code).fetch_optional(&state.pool).await.ok().flatten();
            let (cid, ruri, scope, cc, ccm, uid, sub, consumed) = match crow { Some(r) => r, None => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_grant","error_description":"invalid code"}))).into_response() };
            if consumed || cid != client_id || (!redirect_uri.is_empty() && ruri != redirect_uri) { return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_grant"}))).into_response(); }
            if let Some(challenge) = cc {
                let verifier = match verifier { Some(v) => v, None => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_request","error_description":"code_verifier required"}))).into_response() };
                let computed = if ccm.as_deref() == Some("plain") { verifier.clone() } else { pkce_challenge(&verifier) };
                if computed != challenge { return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_grant","error_description":"pkce failed"}))).into_response(); }
            }
            let _ = sqlx::query("UPDATE oauth_codes SET consumed=true WHERE code=$1").bind(&code).execute(&state.pool).await;
            // email for token: lookup user
            let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id=$1").bind(uid).fetch_optional(&state.pool).await.ok().flatten().unwrap_or_else(|| format!("{}@unknown", sub));
            let resp = issue_tokens(&state, &client_id, uid, &sub, &email, &scope).await;
            (StatusCode::OK, Json(resp)).into_response()
        }
        "refresh_token" => {
            let rt = form.get("refresh_token").cloned().unwrap_or_default();
            let hash = sha256_hex(&rt);
            let row: Option<(uuid::Uuid, String, String, String)> = sqlx::query_as("SELECT user_id, oidc_sub, scope, client_id FROM oauth_refresh_tokens WHERE token_hash=$1 AND revoked=false AND expires_at > now()").bind(&hash).fetch_optional(&state.pool).await.ok().flatten();
            let (uid, sub, scope, rcid) = match row { Some(r) => r, None => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_grant","error_description":"bad refresh token"}))).into_response() };
            if rcid != client_id { return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_grant"}))).into_response(); }
            let _ = sqlx::query("UPDATE oauth_refresh_tokens SET revoked=true WHERE token_hash=$1").bind(&hash).execute(&state.pool).await;
            let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id=$1").bind(uid).fetch_optional(&state.pool).await.ok().flatten().unwrap_or_else(|| format!("{}@unknown", sub));
            let resp = issue_tokens(&state, &client_id, uid, &sub, &email, &scope).await;
            (StatusCode::OK, Json(resp)).into_response()
        }
        _ => (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"unsupported_grant_type"}))).into_response(),
    }
}

async fn issue_tokens(state: &AppState, client_id: &str, uid: uuid::Uuid, sub: &str, email: &str, scope: &str) -> serde_json::Value {
    let cfg = &state.config;
    let exp = (chrono::Utc::now().timestamp() + 3600) as usize;
    let claims = serde_json::json!({"sub": sub, "email": email, "user_id": uid.to_string(), "uid": uid.to_string(), "iss": "homepage", "aud": cfg.public_origin, "exp": exp, "scope": scope, "client_id": client_id});
    let key = jsonwebtoken::EncodingKey::from_secret(cfg.session_secret.as_bytes());
    let access = jsonwebtoken::encode(&jsonwebtoken::Header::default(), &claims, &key).unwrap_or_default();
    let refresh = rand_str(48);
    let hash = sha256_hex(&refresh);
    let _ = sqlx::query("INSERT INTO oauth_refresh_tokens (id, client_id, user_id, oidc_sub, token_hash, scope) VALUES (gen_random_uuid(),$1,$2,$3,$4,$5)").bind(client_id).bind(uid).bind(sub).bind(&hash).bind(scope).execute(&state.pool).await;
    serde_json::json!({"access_token": access, "token_type": "Bearer", "expires_in": 3600, "refresh_token": refresh, "scope": scope})
}

fn client_auth(headers: &HeaderMap, form: &HashMap<String, String>) -> (Option<String>, Option<String>) {
    if let Some(h) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if h.to_lowercase().starts_with("basic ") {
            use base64::{Engine, engine::general_purpose::STANDARD};
            if let Ok(dec) = STANDARD.decode(h[6..].trim()) {
                if let Ok(s) = String::from_utf8(dec) {
                    let mut it = s.splitn(2, ':');
                    if let (Some(a), Some(b)) = (it.next(), it.next()) { return (Some(a.to_string()), Some(b.to_string())); }
                }
            }
        }
    }
    (form.get("client_id").cloned(), form.get("client_secret").cloned())
}

// ---------------- well-known ----------------
async fn h_wk_protected_resource(State(state): State<AppState>) -> impl IntoResponse {
    let resource = format!("{}/mcp", state.config.public_origin);
    let mut json = serde_json::json!({"resource": resource, "authorization_servers": []});
    if let Some(issuer) = &state.config.oidc_issuer {
        json["authorization_servers"] = serde_json::json!([issuer.trim_end_matches('/')]);
    } else {
        json["authorization_servers"] = serde_json::json!([state.config.public_origin]);
    }
    Json(json)
}
async fn h_wk_auth_server(State(state): State<AppState>) -> impl IntoResponse {
    // if upstream Zitadel discovery available, proxy parts; else return local bridge metadata
    if let Some(d) = state.discovery().await {
        return Json(d);
    }
    let origin = &state.config.public_origin;
    Json(serde_json::json!({
        "issuer": origin,
        "authorization_endpoint": format!("{}/oauth/authorize", origin),
        "token_endpoint": format!("{}/oauth/token", origin),
        "registration_endpoint": format!("{}/oauth/register", origin),
        "jwks_uri": state.config.oidc_issuer.clone().map(|i| format!("{}/.well-known/openid-configuration", i.trim_end_matches('/'))).unwrap_or_default(),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code","refresh_token"],
        "code_challenge_methods_supported": ["S256","plain"],
        "token_endpoint_auth_methods_supported": ["client_secret_basic","client_secret_post"]
    }))
}
async fn h_wk_openid(State(state): State<AppState>) -> impl IntoResponse {
    if let Some(d) = state.discovery().await { return Json(d); }
    let origin = &state.config.public_origin;
    Json(serde_json::json!({
        "issuer": origin,
        "authorization_endpoint": format!("{}/oauth/authorize", origin),
        "token_endpoint": format!("{}/oauth/token", origin),
        "jwks_uri": format!("{}/.well-known/jwks.json", origin),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"]
    }))
}

// ---------------- static ----------------
async fn h_robots() -> impl IntoResponse {
    ([("content-type", "text/plain")], "User-agent: *\nDisallow: /\n")
}

async fn h_static(req: Request) -> impl IntoResponse {
    let path = req.uri().path();
    let file_path = if path == "/" { "index.html" } else { path.trim_start_matches('/') };
    if let Some(content) = Assets::get(file_path) {
        let mime = mime_guess::from_path(file_path).first_or_octet_stream();
        let mut resp = (StatusCode::OK, content.data).into_response();
        resp.headers_mut().insert("Content-Type", HeaderValue::from_str(mime.as_ref()).unwrap());
        if file_path == "index.html" {
            // HTML must revalidate so new builds are picked up immediately
            resp.headers_mut().insert("Cache-Control", HeaderValue::from_str("no-cache, must-revalidate").unwrap());
        } else {
            resp.headers_mut().insert("Cache-Control", HeaderValue::from_str("public, max-age=31536000, immutable").unwrap());
        }
        resp
    } else if Assets::get("index.html").is_some() {
        // SPA fallback for non-API routes
        if path.starts_with("/api") || path.starts_with("/auth") || path.starts_with("/mcp") || path.starts_with("/.well-known") || path.starts_with("/oauth") {
            return (StatusCode::NOT_FOUND, "not found").into_response();
        }
        let content = Assets::get("index.html").unwrap();
        let mut resp = (StatusCode::OK, content.data).into_response();
        resp.headers_mut().insert("Content-Type", HeaderValue::from_str("text/html").unwrap());
        resp.headers_mut().insert("Cache-Control", HeaderValue::from_str("no-cache").unwrap());
        resp
    } else {
        (StatusCode::NOT_FOUND, "frontend not built (run web build)").into_response()
    }
}

// ---------------- helpers ----------------
fn rand_str(n: usize) -> String {
    use rand::Rng;
    let mut r = rand::thread_rng();
    (0..n).map(|_| { let b: u8 = r.gen_range(0..62); if b < 26 { (b'a' + b) as char } else if b < 52 { (b'A' + b - 26) as char } else { (b'0' + b - 52) as char } }).collect()
}
fn pkce_challenge(verifier: &str) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use sha2::{Sha256, Digest};
    let mut h = Sha256::new(); h.update(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(h.finalize())
}
fn sha256_hex(s: &str) -> String {
    use sha2::{Sha256, Digest};
    let mut h = Sha256::new(); h.update(s.as_bytes());
    hex::encode(h.finalize())
}
fn urlencoding(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b { b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char), _ => out.push_str(&format!("%{:02X}", b)) }
    }
    out
}
fn parse_cookies(headers: &HeaderMap) -> HashMap<String, String> {
    let mut m = HashMap::new();
    if let Some(raw) = headers.get("cookie").and_then(|v| v.to_str().ok()) {
        for part in raw.split(';') {
            let p = part.trim();
            if let Some(eq) = p.find('=') { m.insert(p[..eq].to_string(), p[eq+1..].to_string()); }
        }
    }
    m
}

// ---------------- main ----------------
#[tokio::main]
async fn main() {
    let config = Config::from_env();
    let bind = config.bind_addr.clone();
    println!("[homepage] starting bind={} oidc={:?} public={}", bind, config.oidc_issuer, config.public_origin);
    let pool = db::init_pool(&config.database_url).await.expect("db init failed");
    let state = AppState::new(pool, config);
    let app = Router::new()
        // health
        .route("/healthz", get(|| async { (StatusCode::OK, "ok") }))
        .route("/robots.txt", get(h_robots))
        .route("/api/healthz", get(|| async { (StatusCode::OK, Json(serde_json::json!({"ok": true}))) }))
        // auth
        .route("/auth/login", get(h_auth_login))
        .route("/auth/callback", get(h_auth_callback))
        .route("/auth/logout", get(h_auth_logout))
        // oauth bridge
        .route("/oauth/register", post(h_oauth_register))
        .route("/oauth/authorize", get(h_oauth_authorize))
        .route("/oauth/callback", get(h_oauth_callback))
        .route("/oauth/token", post(h_oauth_token))
        // well-known
        .route("/.well-known/oauth-protected-resource", get(h_wk_protected_resource))
        .route("/.well-known/oauth-protected-resource/mcp", get(h_wk_protected_resource))
        .route("/.well-known/oauth-authorization-server", get(h_wk_auth_server))
        .route("/.well-known/openid-configuration", get(h_wk_openid))
        // api
        .route("/api/me", get(api::h_me))
        .route("/api/users", get(api::h_users))
        .route("/api/items", get(api::h_list_items).post(api::h_create_item))
        .route("/api/items/quick", post(api::h_quick_create))
        .route("/api/items/{id}", get(api::h_get_item).patch(api::h_update_item).delete(api::h_delete_item))
        .route("/api/items/{id}/links", post(api::h_add_link))
        .route("/api/items/{id}/links/{link_id}", axum::routing::delete(api::h_delete_link))
        .route("/api/folders", get(api::h_list_folders).post(api::h_create_folder))
        .route("/api/folders/{id}", axum::routing::delete(api::h_delete_folder))
        .route("/api/tags", get(api::h_list_tags).post(api::h_create_tag))
        .route("/api/recent", get(api::h_recent).post(api::h_record_recent))
        .route("/api/search", get(api::h_search))
        .route("/api/autocomplete", get(api::h_autocomplete))
        .route("/api/stats", get(api::h_stats))
        // mcp
        .route("/mcp", post(mcp::handle_mcp).get(|| async { (StatusCode::OK, Json(serde_json::json!({"name":"homepage-mcp","version":"0.1.0","protocol":"streamable-http","tools":["list_items","search_items","get_item","create_item","quick_create","update_item","delete_item","add_link","list_folders","create_folder","list_tags","get_stats"]}))) }))
        // static fallback (must be last)
        .route("/", get(h_static))
        .route("/{*path}", get(h_static))
        .layer(middleware::from_fn_with_state(state.clone(), auth_middleware))
        .with_state(state);
    // static path needs Body handling; axum router handles /*path; ensure fallback for root also works (route /*path catches /)
    let listener = tokio::net::TcpListener::bind(&bind).await.expect("bind failed");
    println!("[homepage] listening on {}", bind);
    axum::serve(listener, app).await.expect("serve failed");
}
