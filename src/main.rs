mod api;
mod auth;
mod config;
mod db;
mod export;
mod folders;
mod import_parse;
mod imports;
mod jobs;
mod mcp;
mod metrics;
mod models;
mod observability;
mod preview;

use axum::{
    extract::{MatchedPath, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use rust_embed::RustEmbed;
use std::collections::HashMap;
use tower_http::compression::CompressionLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;
use tracing::Instrument;

use auth::{AppState, AuthUser};
use config::Config;

type PendingRow = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);
type CodeRow = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    uuid::Uuid,
    String,
    bool,
);

#[derive(RustEmbed)]
#[folder = "web/dist"]
struct Assets;

fn public_path(path: &str) -> bool {
    if path == "/"
        || path.starts_with("/assets/")
        || path == "/favicon.ico"
        || path == "/healthz"
        || path == "/readyz"
        || path == "/metrics"
        || path == "/robots.txt"
    {
        return true;
    }
    if path.starts_with("/auth/")
        || path.starts_with("/.well-known/")
        || path.starts_with("/oauth/")
    {
        return true;
    }
    if path == "/api/healthz" || path == "/api/health" {
        return true;
    }
    // static files (js/css/png) - check via Assets existence: treat known extensions as public
    if path.ends_with(".js")
        || path.ends_with(".css")
        || path.ends_with(".svg")
        || path.ends_with(".png")
        || path.ends_with(".ico")
        || path.ends_with(".json")
        || path.ends_with(".woff2")
    {
        return true;
    }
    false
}

async fn auth_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, Response> {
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

async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
    is_mcp: bool,
) -> Result<AuthUser, Response> {
    let cfg = &state.config;
    if cfg.disable_auth {
        // dev user
        let uid: Option<uuid::Uuid> =
            sqlx::query_scalar("SELECT id FROM users WHERE oidc_sub='dev-user'")
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten();
        let uid = uid.unwrap_or(uuid::Uuid::nil());
        // Run through the same admin-checked impersonation path as real auth.
        let mut eff = apply_impersonation(
            state,
            uid,
            "dev-user",
            "dev@localhost",
            Some("Dev User".into()),
            headers,
        )
        .await;
        eff.via = "dev".into();
        return Ok(eff);
    }
    // 1) Bearer token: try bridge JWT then Zitadel
    if let Some(tok) = auth::get_bearer(headers) {
        // bridge token (HS256 linq iss, aud must be PUBLIC_ORIGIN)
        let bridge_res = auth::decode_bridge_token(cfg, &tok);
        if let Err(e) = &bridge_res {
            if matches!(e.kind(), jsonwebtoken::errors::ErrorKind::InvalidAudience) {
                state
                    .metrics
                    .inc("auth_failures_total", &[("reason", "audience_mismatch")]);
            }
        }
        if let Ok(c) = bridge_res {
            let sub = c
                .get("sub")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let email = c
                .get("email")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let user_id: uuid::Uuid = c
                .get("user_id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse().ok())
                .or_else(|| {
                    c.get("uid")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.parse().ok())
                })
                .unwrap_or(uuid::Uuid::nil());
            let eff = apply_impersonation(state, user_id, &sub, &email, None, headers).await;
            let mut eff = eff;
            eff.via = "bearer".into();
            return Ok(eff);
        }
        // Zitadel / generic OIDC access or id token
        if let Some(user) = validate_oidc_token(state, &tok).await {
            let eff = apply_impersonation(
                state,
                user.user_id,
                &user.oidc_sub,
                &user.email,
                user.display_name.clone(),
                headers,
            )
            .await;
            // preserve via bearer
            let mut eff = eff;
            eff.via = "bearer".into();
            return Ok(eff);
        }
        // invalid bearer -> 401
        state
            .metrics
            .inc("auth_failures_total", &[("reason", "invalid_token")]);
        return Err(unauthorized(state, true, "invalid token"));
    }
    // 2) Session cookie
    if let Some(token) = auth::get_session_token(headers) {
        if let Some(claims) = auth::parse_session(cfg, &token) {
            let row: Option<(bool, bool)> =
                sqlx::query_as("SELECT is_admin, can_impersonate FROM users WHERE id=$1")
                    .bind(claims.user_id)
                    .fetch_optional(&state.pool)
                    .await
                    .ok()
                    .flatten();
            let (is_admin, can_imp) = row.unwrap_or((false, false));
            let eff = apply_impersonation(
                state,
                claims.user_id,
                &claims.sub,
                &claims.email,
                None,
                headers,
            )
            .await;
            // override admin from row (already in apply? apply recomputes)
            let _ = (is_admin, can_imp);
            let mut eff = eff;
            eff.via = "cookie".into();
            return Ok(eff);
        }
    }
    state
        .metrics
        .inc("auth_failures_total", &[("reason", "unauthorized")]);
    Err(unauthorized(state, is_mcp, "unauthorized"))
}

// (is_mcp passed from middleware)

async fn apply_impersonation(
    state: &AppState,
    user_id: uuid::Uuid,
    sub: &str,
    email: &str,
    display_name: Option<String>,
    headers: &HeaderMap,
) -> AuthUser {
    let cfg = &state.config;
    let row: Option<(bool, bool, Option<String>)> =
        sqlx::query_as("SELECT is_admin, can_impersonate, display_name FROM users WHERE id=$1")
            .bind(user_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let (is_admin_db, _can_imp_db, disp_db) = row.unwrap_or((false, false, None));
    let is_admin_email = cfg.is_admin_email(email);
    let is_admin = is_admin_db || is_admin_email;
    // Impersonation is an admin capability only (no sticky non-admin grants)
    // and the whole feature is opt-in via IMPERSONATION_ENABLED.
    let can_imp = is_admin && cfg.impersonation_enabled;
    let display_name = display_name.or(disp_db);
    let imp_sub = headers
        .get("x-impersonate-sub")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .or_else(|| {
            headers
                .get("x-impersonate-user")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
        });
    let imp_email = headers
        .get("x-impersonate-email")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let imp_id = headers
        .get("x-impersonate-user-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<uuid::Uuid>().ok());
    if can_imp {
        let target: Option<(uuid::Uuid, String)> = if let Some(id) = imp_id {
            sqlx::query_as::<_, (uuid::Uuid, String)>("SELECT id, email FROM users WHERE id=$1")
                .bind(id)
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten()
        } else if let Some(s) = imp_sub {
            sqlx::query_as::<_, (uuid::Uuid, String)>(
                "SELECT id, email FROM users WHERE oidc_sub=$1 OR email=$1",
            )
            .bind(&s)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten()
        } else if let Some(e) = imp_email {
            sqlx::query_as::<_, (uuid::Uuid, String)>("SELECT id, email FROM users WHERE email=$1")
                .bind(&e)
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        if let Some((tid, tmail)) = target {
            if tid != user_id {
                let key = (user_id, tid);
                let mut set = state.impersonation_active.lock().await;
                if set.insert(key) {
                    tracing::warn!(actor_id = %user_id, target_id = %tid, actor_email = %email, target_email = %tmail, action = "impersonation_start", "impersonation started");
                }
                drop(set);
                return AuthUser {
                    user_id,
                    effective_user_id: tid,
                    oidc_sub: sub.to_string(),
                    email: email.to_string(),
                    display_name,
                    is_admin,
                    can_impersonate: can_imp,
                    impersonating: Some(tmail),
                    via: "cookie".into(),
                };
            }
        }
    }
    // Stop audit: actor previously impersonating, now making a plain request.
    {
        let mut set = state.impersonation_active.lock().await;
        let keys: Vec<(uuid::Uuid, uuid::Uuid)> =
            set.iter().filter(|(a, _)| *a == user_id).cloned().collect();
        for (a, tid) in keys {
            set.remove(&(a, tid));
            let target_email: Option<String> =
                sqlx::query_scalar("SELECT email FROM users WHERE id=$1")
                    .bind(tid)
                    .fetch_optional(&state.pool)
                    .await
                    .ok()
                    .flatten();
            tracing::warn!(actor_id = %a, target_id = %tid, actor_email = %email, target_email = %target_email.clone().unwrap_or_default(), action = "impersonation_stop", "impersonation stopped");
        }
    }
    AuthUser {
        user_id,
        effective_user_id: user_id,
        oidc_sub: sub.to_string(),
        email: email.to_string(),
        display_name,
        is_admin,
        can_impersonate: can_imp,
        impersonating: None,
        via: "cookie".into(),
    }
}

async fn oidc_userinfo(state: &AppState, access_token: &str) -> Option<serde_json::Value> {
    let issuer = state.config.server_issuer()?;
    let issuer_norm = issuer.trim_end_matches('/').to_string();
    let url = format!("{}/oidc/v1/userinfo", issuer_norm);
    let client = reqwest::Client::new();
    let mut req = client.get(&url).bearer_auth(access_token);
    if let Some(h) = state.config.host_override() {
        req = req.header("host", h);
    }
    let res = req.send().await.ok()?;
    if res.status().is_success() {
        if let Ok(v) = res.json::<serde_json::Value>().await {
            if let Some(aud) = v.get("aud") {
                let allowed = state.config.allowed_audiences();
                if !allowed.is_empty() && !auth::aud_matches(&allowed, aud) {
                    return None;
                }
            }
            return Some(v);
        }
    }
    // Fallback: introspect (audience-specific tokens may fail userinfo but introspect)
    if let (Some(cid), Some(secret)) = (
        &state.config.oidc_client_id,
        &state.config.oidc_client_secret,
    ) {
        let iurl = format!("{}/oauth/v2/introspect", issuer_norm);
        let mut ireq = client
            .post(&iurl)
            .basic_auth(cid, Some(secret))
            .form(&[("token", access_token)]);
        if let Some(h) = state.config.host_override() {
            ireq = ireq.header("host", h);
        }
        let ires = ireq.send().await.ok()?;
        if !ires.status().is_success() {
            return None;
        }
        let v = ires.json::<serde_json::Value>().await.ok()?;
        if let Some(aud) = v.get("aud") {
            let allowed = state.config.allowed_audiences();
            if !allowed.is_empty() && !auth::aud_matches(&allowed, aud) {
                return None;
            }
        }
        if v.get("active").and_then(|x| x.as_bool()) == Some(true) {
            // Build minimal userinfo from introspection (sub/username)
            let mut info = serde_json::json!({});
            if let Some(sub) = v.get("sub") {
                info["sub"] = sub.clone();
            }
            if let Some(u) = v.get("username") {
                info["preferred_username"] = u.clone();
            }
            return Some(info);
        }
    }
    None
}

fn display_from_claims(c: &auth::OidcClaims) -> Option<String> {
    if let Some(n) = &c.name {
        if !n.is_empty() {
            return Some(n.clone());
        }
    }
    let full = [c.given_name.clone(), c.family_name.clone()]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !full.is_empty() {
        return Some(full);
    }
    c.preferred_username.clone()
}

async fn validate_oidc_token_enriched(
    state: &AppState,
    token: &str,
    access_token: Option<&str>,
) -> Option<AuthUser> {
    let cfg = &state.config;
    let issuer = cfg.oidc_issuer.clone()?;
    let issuer_norm = issuer.trim_end_matches('/').to_string();
    // Opaque access token path (Zitadel v3 issues opaque): not a JWT -> use userinfo
    let is_jwt = token.split('.').count() == 3;
    if !is_jwt {
        // must be an access token; validate via introspection/userinfo
        let info = oidc_userinfo(state, token).await?;
        let sub = info.get("sub")?.as_str()?.to_string();
        let email = info
            .get("email")
            .and_then(|v| v.as_str())
            .unwrap_or(&format!("{}@unknown", sub))
            .to_string();
        let display = info
            .get("name")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                let g = info
                    .get("given_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let f = info
                    .get("family_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let full = format!("{} {}", g, f).trim().to_string();
                if full.is_empty() {
                    None
                } else {
                    Some(full)
                }
            })
            .or_else(|| {
                info.get("preferred_username")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            });
        let verified = auth::email_verified_value(info.get("email_verified"));
        if !auth::require_email_verified(verified, cfg.oidc_allow_unverified_email) {
            state
                .metrics
                .inc("auth_failures_total", &[("reason", "email_unverified")]);
            return None;
        }
        let mut roles: Vec<String> = Vec::new();
        for k in [
            "roles",
            "permissions",
            "groups",
            "urn:zitadel:iam:org:project:roles",
        ] {
            if let Some(v) = info.get(k) {
                roles.extend(auth::role_names_from_value(v));
            }
        }
        let is_admin =
            cfg.is_admin_email(&email) || roles.iter().any(|r| cfg.oidc_admin_roles.contains(r));
        let uid = auth::upsert_user(
            &state.pool,
            cfg,
            &sub,
            &email,
            display.clone(),
            info.get("picture")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            is_admin,
        )
        .await;
        return Some(AuthUser {
            user_id: uid,
            effective_user_id: uid,
            oidc_sub: sub,
            email: email.clone(),
            display_name: display,
            is_admin,
            can_impersonate: is_admin,
            impersonating: None,
            via: "bearer".into(),
        });
    }
    let keys = state.jwks().await?;
    if keys.is_empty() {
        return None;
    }
    let header = jsonwebtoken::decode_header(token).ok()?;
    let kid = header.kid.clone()?;
    let jwk = keys
        .iter()
        .find(|k| k.common.key_id.as_deref() == Some(kid.as_str()))
        .or(keys.first())?;
    let key = jsonwebtoken::DecodingKey::from_jwk(jwk).ok()?;
    let mut v = jsonwebtoken::Validation::new(header.alg);
    v.set_issuer(&[issuer_norm.as_str()]);
    v.validate_exp = true;
    let allowed_auds = cfg.allowed_audiences();
    if allowed_auds.is_empty() {
        v.validate_aud = false;
    } else {
        v.validate_aud = true;
        let refs: Vec<&str> = allowed_auds.iter().map(|s| s.as_str()).collect();
        v.set_audience(&refs);
    }
    let decoded = jsonwebtoken::decode::<auth::OidcClaims>(token, &key, &v).ok()?;
    let c = decoded.claims;
    let mut email = c.email.clone();
    let mut display = display_from_claims(&c);
    let pic = c.picture.clone();
    let mut verified = auth::email_verified_value(c.email_verified.as_ref());
    if email.is_none() || display.is_none() || verified.is_none() {
        let at = access_token.unwrap_or(token);
        if let Some(info) = oidc_userinfo(state, at).await {
            if email.is_none() {
                email = info
                    .get("email")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
            }
            if display.is_none() {
                display = info
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
            }
            if verified.is_none() {
                verified = auth::email_verified_value(info.get("email_verified"));
            }
        }
    }
    if !auth::require_email_verified(verified, cfg.oidc_allow_unverified_email) {
        state
            .metrics
            .inc("auth_failures_total", &[("reason", "email_unverified")]);
        return None;
    }
    let email = email.unwrap_or_else(|| format!("{}@unknown", c.sub));
    let is_admin_claim = auth::claims_is_admin(&c, &cfg.admin_emails, &cfg.oidc_admin_roles);
    let uid = auth::upsert_user(
        &state.pool,
        cfg,
        &c.sub,
        &email,
        display.clone(),
        pic,
        is_admin_claim,
    )
    .await;
    let is_admin = is_admin_claim || cfg.is_admin_email(&email);
    Some(AuthUser {
        user_id: uid,
        effective_user_id: uid,
        oidc_sub: c.sub,
        email: email.clone(),
        display_name: display,
        is_admin,
        can_impersonate: is_admin,
        impersonating: None,
        via: "bearer".into(),
    })
}

async fn validate_oidc_token(state: &AppState, token: &str) -> Option<AuthUser> {
    validate_oidc_token_enriched(state, token, None).await
}

fn unauthorized(state: &AppState, is_mcp: bool, msg: &str) -> Response {
    if is_mcp {
        let meta = format!(
            "{}/.well-known/oauth-protected-resource",
            state.config.public_origin
        );
        let mut resp = (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error":"unauthorized","error_description": msg})),
        )
            .into_response();
        resp.headers_mut().insert(
            "WWW-Authenticate",
            HeaderValue::from_str(&format!("Bearer resource_metadata=\"{}\"", meta)).unwrap(),
        );
        resp.headers_mut()
            .insert("Cache-Control", HeaderValue::from_str("no-store").unwrap());
        resp
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error":"unauthorized","error_description": msg})),
        )
            .into_response()
    }
}

// ---------------- OIDC web flow ----------------
#[derive(serde::Deserialize)]
struct LoginQuery {
    return_to: Option<String>,
    redirect: Option<String>,
}

async fn h_auth_login(
    State(state): State<AppState>,
    Query(q): Query<LoginQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let cfg = &state.config;
    if cfg.disable_auth {
        return Redirect::to("/").into_response();
    }
    if !cfg.oidc_enabled() {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"OIDC not configured","hint":"set OIDC_ISSUER, OIDC_CLIENT_ID, OIDC_CLIENT_SECRET"}))).into_response();
    }
    // already logged in?
    if let Some(tok) = auth::get_session_token(&headers) {
        if auth::parse_session(cfg, &tok).is_some() {
            let dest = q.return_to.or(q.redirect).unwrap_or_else(|| "/".into());
            let dest = if dest.starts_with('/') {
                dest
            } else {
                "/".into()
            };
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
    let return_to = if return_to.starts_with('/') {
        return_to
    } else {
        "/".into()
    };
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
    for (base, v) in [
        ("linq_pkce", verifier),
        ("linq_state", state_val),
        ("linq_return", return_to),
    ] {
        let k = auth::prefixed_cookie_name(cfg, base);
        let mut c = cookie::Cookie::new(k, v);
        c.set_path("/");
        c.set_http_only(true);
        c.set_same_site(cookie::SameSite::Lax);
        if cfg.cookie_secure {
            c.set_secure(true);
        }
        c.set_max_age(cookie::time::Duration::minutes(10));
        resp.headers_mut()
            .append("Set-Cookie", HeaderValue::from_str(&c.to_string()).unwrap());
    }
    resp
}

#[derive(serde::Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

async fn h_auth_callback(
    State(state): State<AppState>,
    Query(q): Query<CallbackQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let cfg = &state.config;
    if cfg.disable_auth {
        return Redirect::to("/").into_response();
    }
    if let Some(e) = q.error {
        return (
            StatusCode::BAD_REQUEST,
            format!(
                "OIDC error: {} {}",
                e,
                q.error_description.unwrap_or_default()
            ),
        )
            .into_response();
    }
    let code = match q.code {
        Some(c) => c,
        None => return (StatusCode::BAD_REQUEST, "missing code").into_response(),
    };
    // cookies
    let cookies = parse_cookies(&headers);
    let verifier = cookies
        .get("__Host-linq_pkce")
        .or_else(|| cookies.get("linq_pkce"))
        .or_else(|| cookies.get("__Host-homepage_pkce"))
        .or_else(|| cookies.get("homepage_pkce"))
        .cloned()
        .unwrap_or_default();
    let expected_state = cookies
        .get("__Host-linq_state")
        .or_else(|| cookies.get("linq_state"))
        .or_else(|| cookies.get("__Host-homepage_state"))
        .or_else(|| cookies.get("homepage_state"))
        .cloned()
        .unwrap_or_default();
    if !expected_state.is_empty() && Some(&expected_state) != q.state.as_ref() {
        state
            .metrics
            .inc("auth_failures_total", &[("reason", "state_mismatch")]);
        return (StatusCode::BAD_REQUEST, "state mismatch").into_response();
    }
    let return_to = cookies
        .get("__Host-linq_return")
        .or_else(|| cookies.get("linq_return"))
        .or_else(|| cookies.get("__Host-homepage_return"))
        .or_else(|| cookies.get("homepage_return"))
        .cloned()
        .unwrap_or_else(|| "/".into());
    let return_to = if return_to.starts_with('/') {
        return_to
    } else {
        "/".into()
    };
    let issuer = cfg.server_issuer().unwrap_or_default();
    let issuer_norm = issuer.trim_end_matches('/').to_string();
    let token_url = format!("{}/oauth/v2/token", issuer_norm);
    let client = reqwest::Client::new();
    let mut treq = client
        .post(&token_url)
        .basic_auth(
            cfg.oidc_client_id.clone().unwrap_or_default(),
            Some(cfg.oidc_client_secret.clone().unwrap_or_default()),
        )
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &cfg.effective_redirect_uri()),
            ("code_verifier", &verifier),
        ]);
    if let Some(h) = cfg.host_override() {
        treq = treq.header("host", h);
    }
    let res = treq.send().await;
    let tjson: serde_json::Value = match res {
        Ok(r) => match r.json().await {
            Ok(v) => v,
            Err(_) => return (StatusCode::BAD_GATEWAY, "token json parse failed").into_response(),
        },
        Err(e) => {
            tracing::error!(error = %e, "oidc token request failed");
            return (StatusCode::BAD_GATEWAY, "token request failed").into_response();
        }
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
    resp.headers_mut().append(
        "Set-Cookie",
        HeaderValue::from_str(&auth::session_cookie(cfg, &sess)).unwrap(),
    );
    for ck in auth::clear_cookies(cfg) {
        if ck.contains("pkce") || ck.contains("state") || ck.contains("return") {
            resp.headers_mut()
                .append("Set-Cookie", HeaderValue::from_str(&ck).unwrap());
        }
    }
    resp
}

async fn h_auth_logout(State(state): State<AppState>) -> impl IntoResponse {
    let cfg = &state.config;
    let mut resp = Redirect::to("/").into_response();
    for ck in auth::clear_cookies(cfg) {
        resp.headers_mut()
            .append("Set-Cookie", HeaderValue::from_str(&ck).unwrap());
    }
    if cfg.oidc_enabled() {
        let issuer = cfg.oidc_issuer.clone().unwrap();
        let issuer_norm = issuer.trim_end_matches('/').to_string();
        // try end_session (best effort redirect); client-side callers can use this URL
        // We redirect to "/" and let user hit Zitadel logout separately? Use redirect to end_session.
        // To avoid breaking local flow (Zitadel logout page), do end_session with post_logout_redirect_uri
        let url = format!(
            "{}/oidc/v1/end_session?post_logout_redirect_uri={}&id_token_hint=",
            issuer_norm,
            urlencoding(&format!("{}/", cfg.public_origin))
        );
        // Keep session clear cookie but also redirect to Zitadel logout: we already have resp for "/";
        // override Location to logout url while preserving cookie.
        resp.headers_mut()
            .insert("Location", HeaderValue::from_str(&url).unwrap());
    }
    resp
}

// ---------------- OAuth bridge for MCP (Cursor etc) ----------------
#[derive(serde::Deserialize)]
struct AuthorizeQuery {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    scope: Option<String>,
    state: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
}

async fn h_oauth_register(
    State(state): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let redirect_uris: Vec<String> = body
        .get("redirect_uris")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if redirect_uris.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_request","error_description":"redirect_uris required"}))).into_response();
    }
    for u in &redirect_uris {
        if !redirect_uri_allowed(u, &state.config.oauth_allowed_redirect_origins) {
            // Show the rejected value: clients surface registration failures as a
            // generic "can't sign in", so this is often the only clue the user gets.
            tracing::warn!(redirect_uri = %u, "oauth registration rejected redirect_uri");
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "error": "invalid_redirect_uri",
                    "error_description": format!(
                        "redirect_uri not allowed: {u}; accepted: loopback (127.0.0.1, localhost, [::1]), https://localhost, custom schemes, exact hosted callbacks ({}), and origins in OAUTH_ALLOWED_REDIRECT_ORIGINS. For a hosted client with a fixed per-account callback, pre-register it with: linq oauth-client add --name <client> --redirect-uri {u}",
                        BUILTIN_REDIRECT_URIS.join(", ")
                    )
                })),
            )
                .into_response();
        }
    }
    let client_id = uuid::Uuid::new_v4().to_string();
    let secret = rand_str(48);
    let hash = sha256_hex(&secret);
    let scope = body
        .get("scope")
        .and_then(|v| v.as_str())
        .unwrap_or("openid profile email")
        .to_string();
    let client_name = body
        .get("client_name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let grant_types: Vec<String> = body
        .get("grant_types")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_else(|| vec!["authorization_code".into(), "refresh_token".into()]);
    let response_types: Vec<String> = body
        .get("response_types")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_else(|| vec!["code".into()]);
    let r = sqlx::query("INSERT INTO oauth_clients (client_id, client_secret_hash, client_name, redirect_uris, grant_types, response_types, scope) VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(&client_id).bind(&hash).bind(client_name.as_deref()).bind(&redirect_uris).bind(&grant_types).bind(&response_types).bind(&scope).execute(&state.pool).await;
    if let Err(e) = r {
        tracing::error!(error = %e, "oauth register failed");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error":"internal server error"})),
        )
            .into_response();
    }
    let resp = serde_json::json!({
        "client_id": client_id, "client_secret": secret, "redirect_uris": redirect_uris,
        "grant_types": grant_types, "response_types": response_types, "scope": scope,
        "token_endpoint_auth_method": "client_secret_basic", "client_name": client_name, "created_at": time::OffsetDateTime::now_utc().unix_timestamp()
    });
    (StatusCode::CREATED, Json(resp)).into_response()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Fixed OAuth callbacks of hosted MCP clients that are trusted by default.
/// Exact match only: no other host, port, path or query is covered.
///
/// Gemini is intentionally absent: its callback embeds the user's own Google
/// account id (`https://oauth-redirect.googleusercontent.com/r/user_bound_custom-mcp-...`),
/// so there is no single fixed URI to pin. Register the exact URI it shows with
/// `linq oauth-client add --name Gemini --redirect-uri <uri>` instead.
pub const BUILTIN_REDIRECT_URIS: &[&str] = &["https://claude.ai/api/mcp/auth_callback"];

/// Redirect allowlist for dynamic client registration.
/// Loopback http/https-localhost, custom schemes, and explicit OAUTH_ALLOWED_REDIRECT_ORIGINS pass;
/// any other http/https (public) redirect is rejected by default.
pub fn redirect_uri_allowed(uri: &str, allowed_origins: &[String]) -> bool {
    let uri = uri.trim();
    // Hosted MCP clients that use one fixed callback are allowed by exact match.
    // Claude's hosted surfaces (web, Desktop, iOS, Cowork) all return to this
    // URL, and their sign-in fails before consent if registration is rejected.
    if BUILTIN_REDIRECT_URIS.contains(&uri) {
        return true;
    }
    let Ok(u) = url::Url::parse(uri) else {
        return false;
    };
    let scheme = u.scheme().to_lowercase();
    if scheme.is_empty() {
        return false;
    }
    let host = u.host_str().unwrap_or("").to_lowercase();
    let origin = {
        let h = if host.contains(':') {
            format!("[{}]", host)
        } else {
            host.clone()
        };
        match u.port() {
            Some(port) => format!("{}://{}:{}", scheme, h, port),
            None => format!("{}://{}", scheme, h),
        }
    };
    if allowed_origins
        .iter()
        .any(|o| o.trim_end_matches('/') == origin)
    {
        return true;
    }
    match scheme.as_str() {
        "http" => matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]"),
        "https" => host == "localhost",
        _ => true, // custom scheme (e.g. cursor://, com.example.app:/callback)
    }
}

async fn oauth_session_user(
    state: &AppState,
    headers: &HeaderMap,
) -> Option<(uuid::Uuid, String, String)> {
    let cfg = &state.config;
    if cfg.disable_auth {
        let uid: Option<uuid::Uuid> =
            sqlx::query_scalar("SELECT id FROM users WHERE oidc_sub='dev-user'")
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten();
        return uid.map(|u| (u, "dev-user".into(), "dev@localhost".into()));
    }
    let tok = auth::get_session_token(headers)?;
    auth::parse_session(cfg, &tok).map(|c| (c.user_id, c.sub, c.email))
}

#[allow(clippy::too_many_arguments)]
async fn issue_oauth_code(
    state: &AppState,
    client_id: &str,
    redirect_uri: &str,
    scope: &str,
    code_challenge: Option<&str>,
    code_challenge_method: Option<&str>,
    state_param: Option<&str>,
    uid: uuid::Uuid,
    sub: &str,
) -> Response {
    let code = rand_str(48);
    let _ = sqlx::query("INSERT INTO oauth_codes (code, client_id, redirect_uri, scope, code_challenge, code_challenge_method, user_id, oidc_sub) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(&code).bind(client_id).bind(redirect_uri).bind(scope).bind(code_challenge).bind(code_challenge_method).bind(uid).bind(sub).execute(&state.pool).await;
    let sep = if redirect_uri.contains('?') { "&" } else { "?" };
    let mut url = format!("{}{}code={}", redirect_uri, sep, urlencoding(&code));
    if let Some(s) = state_param {
        url.push_str(&format!("&state={}", urlencoding(s)));
    }
    Redirect::to(&url).into_response()
}

#[allow(clippy::too_many_arguments)]
fn render_consent_page(
    client_name: &str,
    client_id: &str,
    redirect_uri: &str,
    scope: &str,
    state: Option<&str>,
    code_challenge: &str,
    code_challenge_method: &str,
    csrf: &str,
) -> String {
    let redirect_host = url::Url::parse(redirect_uri)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_else(|| redirect_uri.to_string());
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Authorize linq access</title>
<style>body{{font-family:system-ui,sans-serif;background:#121212;color:#fff;display:flex;min-height:100vh;align-items:center;justify-content:center;margin:0}}main{{max-width:480px;width:92%;background:#181818;border:1px solid #2a2a2a;border-radius:16px;padding:28px}}h1{{font-size:20px}}code_server{{color:#1ed760}}.scope{{background:#1f1f1f;border-radius:8px;padding:10px 12px;word-break:break-word}}button{{border:0;border-radius:9999px;padding:10px 20px;font-weight:700;cursor:pointer}}button.allow{{background:#1ed760;color:#000}}button.deny{{background:#2a2a2a;color:#fff}}form{{display:flex;gap:12px;margin-top:20px}}</style></head>
<body><main>
<h1>Allow access to linq?</h1>
<p>Client <strong>{client}</strong> ({client_id}) is requesting access.</p>
<p>It will return you to <code>{host}</code> after you decide.</p>
<p class="scope">Scopes: {scope}</p>
<form method="post" action="/oauth/authorize">
<input type="hidden" name="client_id" value="{client_id}">
<input type="hidden" name="redirect_uri" value="{redirect}">
<input type="hidden" name="scope" value="{scope}">
<input type="hidden" name="state" value="{state}">
<input type="hidden" name="code_challenge" value="{challenge}">
<input type="hidden" name="code_challenge_method" value="{method}">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="allow" type="submit" name="action" value="allow">Allow</button>
<button class="deny" type="submit" name="action" value="deny">Deny</button>
</form>
<p>Only allow clients you trust. You can revoke access by deleting the client registration.</p>
</main></body></html>"#,
        client = html_escape(client_name),
        client_id = html_escape(client_id),
        host = html_escape(&redirect_host),
        scope = html_escape(scope),
        redirect = html_escape(redirect_uri),
        state = html_escape(state.unwrap_or("")),
        challenge = html_escape(code_challenge),
        method = html_escape(code_challenge_method),
        csrf = html_escape(csrf)
    )
}

async fn h_oauth_authorize(
    State(state): State<AppState>,
    Query(q): Query<AuthorizeQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let client_id = match q.client_id {
        Some(c) => c,
        None => return (StatusCode::BAD_REQUEST, "client_id required").into_response(),
    };
    let redirect_uri = match q.redirect_uri {
        Some(r) => r,
        None => return (StatusCode::BAD_REQUEST, "redirect_uri required").into_response(),
    };
    if q.response_type.as_deref() != Some("code") {
        return (StatusCode::BAD_REQUEST, "response_type must be code").into_response();
    }
    if q.code_challenge
        .as_deref()
        .map(|s| s.trim().is_empty())
        .unwrap_or(true)
    {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_request","error_description":"code_challenge required (PKCE)"}))).into_response();
    }
    if let Some(m) = q.code_challenge_method.as_deref() {
        if m != "S256" && m != "plain" {
            return (
                StatusCode::BAD_REQUEST,
                "code_challenge_method must be S256 or plain",
            )
                .into_response();
        }
    }
    let row: Option<(Vec<String>, String, Option<String>)> = sqlx::query_as(
        "SELECT redirect_uris, scope, client_name FROM oauth_clients WHERE client_id=$1",
    )
    .bind(&client_id)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let (uris, default_scope, client_name) = match row {
        Some(r) => r,
        None => return (StatusCode::BAD_REQUEST, "unknown client_id").into_response(),
    };
    if !uris.contains(&redirect_uri) {
        return (StatusCode::BAD_REQUEST, "redirect_uri not registered").into_response();
    }
    let scope = q
        .scope
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_scope);
    let session_user = oauth_session_user(&state, &headers).await;
    if let Some((uid, sub, _email)) = session_user {
        // Prior consent for this user + client: issue directly.
        let consented: Option<uuid::Uuid> =
            sqlx::query_scalar("SELECT id FROM oauth_consents WHERE user_id=$1 AND client_id=$2")
                .bind(uid)
                .bind(&client_id)
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten();
        if consented.is_some() {
            return issue_oauth_code(
                &state,
                &client_id,
                &redirect_uri,
                &scope,
                q.code_challenge.as_deref(),
                q.code_challenge_method.as_deref(),
                q.state.as_deref(),
                uid,
                &sub,
            )
            .await;
        }
        // Explicit consent screen (CSRF double-submit cookie).
        let csrf = rand_str(48);
        let name = client_name.clone().unwrap_or_else(|| client_id.clone());
        let html = render_consent_page(
            &name,
            &client_id,
            &redirect_uri,
            &scope,
            q.state.as_deref(),
            q.code_challenge.as_deref().unwrap_or(""),
            q.code_challenge_method.as_deref().unwrap_or("S256"),
            &csrf,
        );
        let mut resp = (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
            html,
        )
            .into_response();
        let mut c =
            cookie::Cookie::new(auth::prefixed_cookie_name(&state.config, "linq_csrf"), csrf);
        c.set_path("/");
        c.set_http_only(true);
        c.set_same_site(cookie::SameSite::Lax);
        if state.config.cookie_secure {
            c.set_secure(true);
        }
        c.set_max_age(cookie::time::Duration::minutes(10));
        resp.headers_mut()
            .append("Set-Cookie", HeaderValue::from_str(&c.to_string()).unwrap());
        resp.headers_mut()
            .append("Cache-Control", HeaderValue::from_str("no-store").unwrap());
        return resp;
    }
    // no session -> store pending and redirect to login with return_to=authorize url
    let pending_id = uuid::Uuid::new_v4();
    let _ = sqlx::query("INSERT INTO oauth_pending (id, client_id, redirect_uri, scope, code_challenge, code_challenge_method, state, zitadel_state) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(pending_id).bind(&client_id).bind(&redirect_uri).bind(&scope).bind(q.code_challenge.as_deref()).bind(q.code_challenge_method.as_deref()).bind(q.state.as_deref()).bind(pending_id.to_string()).execute(&state.pool).await;
    let mut ret = format!(
        "/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}",
        urlencoding(&client_id),
        urlencoding(&redirect_uri),
        urlencoding(&scope)
    );
    if let Some(s) = &q.state {
        ret.push_str(&format!("&state={}", urlencoding(s)));
    }
    if let Some(c) = &q.code_challenge {
        ret.push_str(&format!("&code_challenge={}", urlencoding(c)));
    }
    if let Some(m) = &q.code_challenge_method {
        ret.push_str(&format!("&code_challenge_method={}", urlencoding(m)));
    }
    Redirect::to(&format!("/auth/login?return_to={}", urlencoding(&ret))).into_response()
}

async fn h_oauth_consent_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: String,
) -> impl IntoResponse {
    let form: HashMap<String, String> = serde_urlencoded::from_str(&body).unwrap_or_default();
    // CSRF: double-submit cookie must match hidden field.
    let cookies = parse_cookies(&headers);
    let cookie_csrf = cookies
        .get("__Host-linq_csrf")
        .or_else(|| cookies.get("linq_csrf"))
        .or_else(|| cookies.get("__Host-homepage_csrf"))
        .or_else(|| cookies.get("homepage_csrf"))
        .cloned()
        .unwrap_or_default();
    let form_csrf = form.get("csrf_token").cloned().unwrap_or_default();
    if cookie_csrf.is_empty() || !constant_time_eq(&cookie_csrf, &form_csrf) {
        state
            .metrics
            .inc("auth_failures_total", &[("reason", "csrf")]);
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"forbidden","error_description":"csrf validation failed"}))).into_response();
    }
    let (uid, sub, _email) = match oauth_session_user(&state, &headers).await {
        Some(u) => u,
        None => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({"error":"unauthorized"})),
            )
                .into_response()
        }
    };
    let client_id = form.get("client_id").cloned().unwrap_or_default();
    let redirect_uri = form.get("redirect_uri").cloned().unwrap_or_default();
    let scope = form
        .get("scope")
        .cloned()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "openid profile email".to_string());
    let state_param = form.get("state").cloned().filter(|s| !s.is_empty());
    let row: Option<(Vec<String>, String)> =
        sqlx::query_as("SELECT redirect_uris, scope FROM oauth_clients WHERE client_id=$1")
            .bind(&client_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let (uris, _def) = match row {
        Some(r) => r,
        None => return (StatusCode::BAD_REQUEST, "unknown client_id").into_response(),
    };
    if !uris.contains(&redirect_uri) {
        return (StatusCode::BAD_REQUEST, "redirect_uri not registered").into_response();
    }
    let action = form.get("action").cloned().unwrap_or_default();
    if action == "deny" {
        let sep = if redirect_uri.contains('?') { "&" } else { "?" };
        let mut url = format!("{}{}error=access_denied", redirect_uri, sep);
        if let Some(s) = &state_param {
            url.push_str(&format!("&state={}", urlencoding(s)));
        }
        return Redirect::to(&url).into_response();
    }
    if action != "allow" {
        return (StatusCode::BAD_REQUEST, "action must be allow or deny").into_response();
    }
    let code_challenge = form
        .get("code_challenge")
        .cloned()
        .filter(|s| !s.trim().is_empty());
    if code_challenge.is_none() {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_request","error_description":"code_challenge required (PKCE)"}))).into_response();
    }
    let code_challenge_method = form
        .get("code_challenge_method")
        .cloned()
        .filter(|s| !s.trim().is_empty());
    let _ = sqlx::query(r#"INSERT INTO oauth_consents (id, user_id, client_id, scope) VALUES (gen_random_uuid(),$1,$2,$3)
        ON CONFLICT (user_id, client_id) DO UPDATE SET scope=excluded.scope, updated_at=now()"#)
        .bind(uid).bind(&client_id).bind(&scope).execute(&state.pool).await;
    issue_oauth_code(
        &state,
        &client_id,
        &redirect_uri,
        &scope,
        code_challenge.as_deref(),
        code_challenge_method.as_deref(),
        state_param.as_deref(),
        uid,
        &sub,
    )
    .await
}

#[derive(serde::Deserialize)]
struct OAuthCallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}
async fn h_oauth_callback(
    State(state): State<AppState>,
    Query(q): Query<OAuthCallbackQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    // This is used if we route Zitadel directly to pending flow. For now, support: if ?pending handled via session, redirect to client.
    // Flow: Zitadel redirects to /oauth/callback?code=...&state=<pending_id>. Exchange, then issue code to client.
    // If no pending (e.g. direct), just redirect to login.
    let cfg = &state.config;
    if let Some(e) = q.error {
        return (
            StatusCode::BAD_REQUEST,
            format!(
                "oidc error {} {}",
                e,
                q.error_description.unwrap_or_default()
            ),
        )
            .into_response();
    }
    let pending_state = q.state.unwrap_or_default();
    let pending_id: Option<uuid::Uuid> = pending_state.parse().ok();
    if !cfg.oidc_enabled() {
        return (StatusCode::SERVICE_UNAVAILABLE, "OIDC not configured").into_response();
    }
    // load pending row
    let pending_row: Option<PendingRow> = match pending_id {
        Some(pid) => sqlx::query_as("SELECT client_id, redirect_uri, scope, code_challenge, code_challenge_method, state FROM oauth_pending WHERE id=$1 AND consumed=false AND expires_at > now()").bind(pid).fetch_optional(&state.pool).await.ok().flatten(),
        None => None,
    };
    let (client_id, redirect_uri, _scope, _cc, _ccm, client_state) = match pending_row {
        Some(r) => r,
        None => return Redirect::to("/auth/login").into_response(),
    };
    let code = match q.code {
        Some(c) => c,
        None => return (StatusCode::BAD_REQUEST, "missing code").into_response(),
    };
    // exchange with Zitadel (verifier stored during login? For pending flow we use linq_pkce cookie from login step? Use empty verifier only if PKCE not required by Zitadel client (needs PKCE?). Our Zitadel client uses S256, so verifier cookie from initial login is needed – but pending flow already completed login, so pkce cookie may be cleared. This path is best-effort; primary path is session auto-approve which does not need Zitadel exchange.
    let cookies = parse_cookies(&headers);
    let verifier = cookies
        .get("__Host-linq_pkce")
        .or_else(|| cookies.get("linq_pkce"))
        .or_else(|| cookies.get("__Host-homepage_pkce"))
        .or_else(|| cookies.get("homepage_pkce"))
        .cloned()
        .unwrap_or_default();
    let issuer = cfg.server_issuer().unwrap_or_default();
    let issuer_norm = issuer.trim_end_matches('/').to_string();
    let token_url = format!("{}/oauth/v2/token", issuer_norm);
    let client = reqwest::Client::new();
    let mut treq = client
        .post(&token_url)
        .basic_auth(
            cfg.oidc_client_id.clone().unwrap_or_default(),
            Some(cfg.oidc_client_secret.clone().unwrap_or_default()),
        )
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &cfg.effective_redirect_uri()),
            ("code_verifier", &verifier),
        ]);
    if let Some(h) = cfg.host_override() {
        treq = treq.header("host", h);
    }
    let res = treq.send().await;
    let tjson: serde_json::Value = match res {
        Ok(r) => match r.json().await {
            Ok(v) => v,
            Err(_) => return (StatusCode::BAD_GATEWAY, "token parse failed").into_response(),
        },
        Err(e) => {
            tracing::error!(error = %e, "oauth callback token failed");
            return (StatusCode::BAD_GATEWAY, "token request failed").into_response();
        }
    };
    if tjson.get("error").is_some() {
        return (StatusCode::BAD_GATEWAY, tjson.to_string()).into_response();
    }
    let id_token = tjson.get("id_token").and_then(|v| v.as_str()).unwrap_or("");
    let access_token = tjson.get("access_token").and_then(|v| v.as_str());
    let user = validate_oidc_token_enriched(&state, id_token, access_token).await;
    let user = match user {
        Some(u) => u,
        None => return (StatusCode::UNAUTHORIZED, "invalid id_token").into_response(),
    };
    let our_code = rand_str(48);
    let _ = sqlx::query("INSERT INTO oauth_codes (code, client_id, redirect_uri, scope, code_challenge, code_challenge_method, user_id, oidc_sub) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)").bind(&our_code).bind(&client_id).bind(&redirect_uri).bind(_scope).bind(_cc).bind(_ccm).bind(user.user_id).bind(&user.oidc_sub).execute(&state.pool).await;
    let sep = if redirect_uri.contains('?') { "&" } else { "?" };
    let mut url = format!("{}{}code={}", redirect_uri, sep, urlencoding(&our_code));
    if let Some(s) = client_state {
        url.push_str(&format!("&state={}", urlencoding(&s)));
    }
    Redirect::to(&url).into_response()
}

async fn h_oauth_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: String,
) -> impl IntoResponse {
    // parse form manually (no extractor to keep body string for basic auth handling)
    let form: HashMap<String, String> = serde_urlencoded::from_str(&body).unwrap_or_default();
    let grant_type = form.get("grant_type").cloned().unwrap_or_default();
    // client auth: basic or form
    let (client_id, client_secret) = client_auth(&headers, &form);
    let client_id = match client_id { Some(c) => c, None => return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error":"invalid_client","error_description":"client auth required"}))).into_response() };
    let secret = client_secret.unwrap_or_default();
    let row: Option<String> =
        sqlx::query_scalar("SELECT client_secret_hash FROM oauth_clients WHERE client_id=$1")
            .bind(&client_id)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
    let expected = match row {
        Some(h) => h,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error":"invalid_client"})),
            )
                .into_response()
        }
    };
    if sha256_hex(&secret) != expected {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error":"invalid_client","error_description":"bad secret"})),
        )
            .into_response();
    }
    match grant_type.as_str() {
        "authorization_code" => {
            let code = match form.get("code") {
                Some(c) => c.clone(),
                None => {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({"error":"invalid_request"})),
                    )
                        .into_response()
                }
            };
            let redirect_uri = form.get("redirect_uri").cloned().unwrap_or_default();
            let verifier = form.get("code_verifier").cloned();
            let crow: Option<CodeRow> = sqlx::query_as("SELECT client_id, redirect_uri, scope, code_challenge, code_challenge_method, user_id, oidc_sub, consumed FROM oauth_codes WHERE code=$1 AND expires_at > now() AND consumed = false").bind(&code).fetch_optional(&state.pool).await.ok().flatten();
            let (cid, ruri, scope, cc, ccm, uid, sub, consumed) = match crow { Some(r) => r, None => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_grant","error_description":"invalid code"}))).into_response() };
            if consumed || cid != client_id || ruri != redirect_uri {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({"error":"invalid_grant"})),
                )
                    .into_response();
            }
            if let Some(challenge) = cc {
                let verifier = match verifier { Some(v) => v, None => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_request","error_description":"code_verifier required"}))).into_response() };
                let computed = if ccm.as_deref() == Some("plain") {
                    verifier.clone()
                } else {
                    pkce_challenge(&verifier)
                };
                if computed != challenge {
                    return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_grant","error_description":"pkce failed"}))).into_response();
                }
            }
            let consumed_res = sqlx::query(
                "UPDATE oauth_codes SET consumed=true WHERE code=$1 AND consumed=false",
            )
            .bind(&code)
            .execute(&state.pool)
            .await;
            if !matches!(consumed_res, Ok(r) if r.rows_affected() > 0) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({"error":"invalid_grant"})),
                )
                    .into_response();
            }
            // email for token: lookup user
            let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id=$1")
                .bind(uid)
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten()
                .unwrap_or_else(|| format!("{}@unknown", sub));
            let resp = issue_tokens(&state, &client_id, uid, &sub, &email, &scope).await;
            (StatusCode::OK, Json(resp)).into_response()
        }
        "refresh_token" => {
            let rt = form.get("refresh_token").cloned().unwrap_or_default();
            let hash = sha256_hex(&rt);
            let row: Option<(uuid::Uuid, String, String, String)> = sqlx::query_as("SELECT user_id, oidc_sub, scope, client_id FROM oauth_refresh_tokens WHERE token_hash=$1 AND revoked=false AND expires_at > now()").bind(&hash).fetch_optional(&state.pool).await.ok().flatten();
            let (uid, sub, scope, rcid) = match row { Some(r) => r, None => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid_grant","error_description":"bad refresh token"}))).into_response() };
            if rcid != client_id {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({"error":"invalid_grant"})),
                )
                    .into_response();
            }
            let _ = sqlx::query("UPDATE oauth_refresh_tokens SET revoked=true WHERE token_hash=$1")
                .bind(&hash)
                .execute(&state.pool)
                .await;
            let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id=$1")
                .bind(uid)
                .fetch_optional(&state.pool)
                .await
                .ok()
                .flatten()
                .unwrap_or_else(|| format!("{}@unknown", sub));
            let resp = issue_tokens(&state, &client_id, uid, &sub, &email, &scope).await;
            (StatusCode::OK, Json(resp)).into_response()
        }
        _ => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":"unsupported_grant_type"})),
        )
            .into_response(),
    }
}

async fn issue_tokens(
    state: &AppState,
    client_id: &str,
    uid: uuid::Uuid,
    sub: &str,
    email: &str,
    scope: &str,
) -> serde_json::Value {
    let cfg = &state.config;
    let exp = (time::OffsetDateTime::now_utc().unix_timestamp() + 3600) as usize;
    let claims = serde_json::json!({"sub": sub, "email": email, "user_id": uid.to_string(), "uid": uid.to_string(), "iss": "linq", "aud": cfg.public_origin, "exp": exp, "scope": scope, "client_id": client_id});
    let key = jsonwebtoken::EncodingKey::from_secret(cfg.session_secret.as_bytes());
    let access =
        jsonwebtoken::encode(&jsonwebtoken::Header::default(), &claims, &key).unwrap_or_default();
    let refresh = rand_str(48);
    let hash = sha256_hex(&refresh);
    let _ = sqlx::query("INSERT INTO oauth_refresh_tokens (id, client_id, user_id, oidc_sub, token_hash, scope) VALUES (gen_random_uuid(),$1,$2,$3,$4,$5)").bind(client_id).bind(uid).bind(sub).bind(&hash).bind(scope).execute(&state.pool).await;
    serde_json::json!({"access_token": access, "token_type": "Bearer", "expires_in": 3600, "refresh_token": refresh, "scope": scope})
}

fn client_auth(
    headers: &HeaderMap,
    form: &HashMap<String, String>,
) -> (Option<String>, Option<String>) {
    if let Some(h) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if h.to_lowercase().starts_with("basic ") {
            use base64::{engine::general_purpose::STANDARD, Engine};
            if let Ok(dec) = STANDARD.decode(h[6..].trim()) {
                if let Ok(s) = String::from_utf8(dec) {
                    let mut it = s.splitn(2, ':');
                    if let (Some(a), Some(b)) = (it.next(), it.next()) {
                        return (Some(a.to_string()), Some(b.to_string()));
                    }
                }
            }
        }
    }
    (
        form.get("client_id").cloned(),
        form.get("client_secret").cloned(),
    )
}

// ---------------- well-known ----------------
async fn h_wk_protected_resource(State(state): State<AppState>) -> impl IntoResponse {
    // Advertise the bridge (this origin) as the authorization server: it supports
    // dynamic client registration, PKCE, browser login + explicit consent, and
    // issuing tokens for this resource. (IdP tokens are still accepted directly
    // by /mcp and /api; discovery simply points clients at the bridge flow.)
    let origin = state.config.public_origin.trim_end_matches('/');
    Json(serde_json::json!({
        "resource": format!("{}/mcp", origin),
        "authorization_servers": [origin],
        "scopes_supported": ["openid", "profile", "email", "offline_access"],
        "bearer_methods_supported": ["header"]
    }))
}
async fn h_wk_auth_server(State(state): State<AppState>) -> impl IntoResponse {
    // Always describe the bridge AS at this origin (never proxy the upstream IdP
    // discovery here): MCP clients use this metadata for DCR + PKCE + consent.
    let origin = state.config.public_origin.trim_end_matches('/');
    Json(serde_json::json!({
        "issuer": origin,
        "authorization_endpoint": format!("{}/oauth/authorize", origin),
        "token_endpoint": format!("{}/oauth/token", origin),
        "registration_endpoint": format!("{}/oauth/register", origin),
        "jwks_uri": format!("{}/.well-known/jwks.json", origin),
        "scopes_supported": ["openid", "profile", "email", "offline_access"],
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256", "plain"],
        "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post"]
    }))
}
async fn h_wk_openid(State(state): State<AppState>) -> impl IntoResponse {
    if let Some(d) = state.discovery().await {
        return Json(d);
    }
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
    (
        [("content-type", "text/plain")],
        "User-agent: *\nDisallow: /\n",
    )
}

async fn h_static(req: Request) -> impl IntoResponse {
    let path = req.uri().path();
    let file_path = if path == "/" {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };
    if let Some(content) = Assets::get(file_path) {
        let mime = mime_guess::from_path(file_path).first_or_octet_stream();
        let mut resp = (StatusCode::OK, content.data).into_response();
        resp.headers_mut().insert(
            "Content-Type",
            HeaderValue::from_str(mime.as_ref()).unwrap(),
        );
        if file_path == "index.html" {
            // HTML must revalidate so new builds are picked up immediately
            resp.headers_mut().insert(
                "Cache-Control",
                HeaderValue::from_str("no-cache, must-revalidate").unwrap(),
            );
        } else {
            resp.headers_mut().insert(
                "Cache-Control",
                HeaderValue::from_str("public, max-age=31536000, immutable").unwrap(),
            );
        }
        resp
    } else if Assets::get("index.html").is_some() {
        // SPA fallback for non-API routes
        if path.starts_with("/api")
            || path.starts_with("/auth")
            || path.starts_with("/mcp")
            || path.starts_with("/.well-known")
            || path.starts_with("/oauth")
        {
            return (StatusCode::NOT_FOUND, "not found").into_response();
        }
        let content = Assets::get("index.html").unwrap();
        let mut resp = (StatusCode::OK, content.data).into_response();
        resp.headers_mut()
            .insert("Content-Type", HeaderValue::from_str("text/html").unwrap());
        resp.headers_mut()
            .insert("Cache-Control", HeaderValue::from_str("no-cache").unwrap());
        resp
    } else {
        (StatusCode::NOT_FOUND, "frontend not built (run web build)").into_response()
    }
}

// ---------------- helpers ----------------
fn rand_str(n: usize) -> String {
    use rand::Rng;
    let mut r = rand::thread_rng();
    (0..n)
        .map(|_| {
            let b: u8 = r.gen_range(0..62);
            if b < 26 {
                (b'a' + b) as char
            } else if b < 52 {
                (b'A' + b - 26) as char
            } else {
                (b'0' + b - 52) as char
            }
        })
        .collect()
}
fn pkce_challenge(verifier: &str) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(h.finalize())
}
fn sha256_hex(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())
}
fn urlencoding(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
fn parse_cookies(headers: &HeaderMap) -> HashMap<String, String> {
    let mut m = HashMap::new();
    if let Some(raw) = headers.get("cookie").and_then(|v| v.to_str().ok()) {
        for part in raw.split(';') {
            let p = part.trim();
            if let Some(eq) = p.find('=') {
                m.insert(p[..eq].to_string(), p[eq + 1..].to_string());
            }
        }
    }
    m
}

/// Extension origins always carry an opaque extension id, e.g.
/// `safari-web-extension://<uuid>` or `chrome-extension://<id>`.
fn is_extension_origin(origin: &str) -> bool {
    const PREFIXES: [&str; 3] = [
        "safari-web-extension://",
        "chrome-extension://",
        "moz-extension://",
    ];
    PREFIXES.iter().any(|prefix| {
        origin.strip_prefix(prefix).is_some_and(|id| {
            !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
    })
}

/// Validate the method and headers an extension CORS preflight asks for.
fn extension_preflight_allowed(method: Option<&str>, headers: Option<&str>) -> bool {
    let method = method.unwrap_or("").trim().to_ascii_uppercase();
    if !matches!(method.as_str(), "GET" | "POST" | "PATCH" | "DELETE") {
        return false;
    }
    match headers {
        None => true,
        Some(raw) => raw
            .split(',')
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .all(|h| matches!(h.as_str(), "authorization" | "content-type" | "accept")),
    }
}

/// Origin validation for mutating `/api` requests. Browser pages must match
/// PUBLIC_ORIGIN or the request Host. Extension pages send their own origin
/// (`safari-web-extension://<uuid>` and the Chromium equivalents); those are
/// accepted only when the request authenticates with a Bearer token, which a
/// cross-origin web page cannot attach without a CORS preflight that linq
/// never grants to web origins. `Origin: null` stays rejected.
fn mutating_api_origin_allowed(
    origin: &str,
    host_header: &str,
    public_origin: &str,
    has_bearer: bool,
) -> bool {
    let origin_trim = origin.trim().trim_end_matches('/');
    let origin_authority = origin_trim
        .split_once("://")
        .map(|(_, rest)| rest.split('/').next().unwrap_or(""))
        .unwrap_or("");
    if origin_trim == public_origin.trim_end_matches('/') {
        return true;
    }
    if !origin_authority.is_empty() && origin_authority.eq_ignore_ascii_case(host_header) {
        return true;
    }
    if has_bearer && is_extension_origin(origin_trim) {
        return true;
    }
    false
}

// ---------------- observability / request protection ----------------
fn rand_hex(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

fn apply_security_headers(resp: &mut Response, state: &AppState, req_is_https: bool) {
    let h = resp.headers_mut();
    let insert = |h: &mut HeaderMap, k: &'static str, v: &str| {
        if let Ok(val) = HeaderValue::from_str(v) {
            h.insert(k, val);
        }
    };
    insert(h, "Content-Security-Policy", "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; frame-ancestors 'none'");
    insert(h, "X-Content-Type-Options", "nosniff");
    insert(h, "Referrer-Policy", "strict-origin-when-cross-origin");
    insert(h, "X-Frame-Options", "DENY");
    insert(
        h,
        "Permissions-Policy",
        "camera=(), microphone=(), geolocation=(), payment=(), usb=()",
    );
    if state.config.public_origin.starts_with("https://") || req_is_https {
        insert(
            h,
            "Strict-Transport-Security",
            "max-age=31536000; includeSubDomains",
        );
    }
}

async fn observability_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let started = std::time::Instant::now();
    let method = req.method().to_string();
    let path = req.uri().path().to_string();
    let is_mutating = !matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS");
    let req_is_https = state.config.public_origin.starts_with("https://")
        || req
            .headers()
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            == Some("https");
    let matched_before = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_string());
    let request_origin = req
        .headers()
        .get("origin")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());
    let has_bearer = auth::get_bearer(req.headers()).is_some();

    // Safari can preflight extension API calls even with a granted host
    // permission. Answer only validated extension origins and only for the
    // methods/headers the extension needs; web-origin preflights still fail.
    if method == "OPTIONS" && path.starts_with("/api/") {
        if let Some(origin) = request_origin.as_deref() {
            if is_extension_origin(origin) {
                let req_method = req
                    .headers()
                    .get("access-control-request-method")
                    .and_then(|v| v.to_str().ok());
                let req_headers = req
                    .headers()
                    .get("access-control-request-headers")
                    .and_then(|v| v.to_str().ok());
                if !extension_preflight_allowed(req_method, req_headers) {
                    let mut resp = (
                        StatusCode::FORBIDDEN,
                        Json(serde_json::json!({"error":"forbidden","error_description":"preflight not allowed"})),
                    )
                        .into_response();
                    apply_security_headers(&mut resp, &state, req_is_https);
                    return resp;
                }
                let mut resp = StatusCode::NO_CONTENT.into_response();
                let h = resp.headers_mut();
                if let Ok(v) = HeaderValue::from_str(origin) {
                    h.insert("Access-Control-Allow-Origin", v);
                }
                h.insert(
                    "Access-Control-Allow-Methods",
                    HeaderValue::from_static("GET, POST, PATCH, DELETE"),
                );
                h.insert(
                    "Access-Control-Allow-Headers",
                    HeaderValue::from_static("Authorization, Content-Type, Accept"),
                );
                h.insert("Access-Control-Max-Age", HeaderValue::from_static("600"));
                h.insert("Vary", HeaderValue::from_static("Origin"));
                apply_security_headers(&mut resp, &state, req_is_https);
                return resp;
            }
        }
    }

    // Origin validation for mutating /api requests (absent Origin = non-browser client, allowed)
    if is_mutating && path.starts_with("/api/") {
        if let Some(origin) = request_origin.as_deref() {
            let host_hdr = req
                .headers()
                .get("host")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let allowed = mutating_api_origin_allowed(
                origin,
                host_hdr,
                &state.config.public_origin,
                has_bearer,
            );
            if !allowed {
                let mut resp = (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":"forbidden","error_description":"origin not allowed"}))).into_response();
                apply_security_headers(&mut resp, &state, req_is_https);
                return resp;
            }
        }
    }

    let request_id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .filter(|s| {
            !s.trim().is_empty()
                && s.len() <= 128
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
        .map(|s| s.to_string())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let trace_id = req
        .headers()
        .get("traceparent")
        .and_then(|v| v.to_str().ok())
        .and_then(|tp| {
            let parts: Vec<&str> = tp.split('-').collect();
            if parts.len() >= 2
                && parts[1].len() == 32
                && parts[1].chars().all(|c| c.is_ascii_hexdigit())
            {
                Some(parts[1].to_lowercase())
            } else {
                None
            }
        })
        .unwrap_or_else(|| rand_hex(16));
    let span_id = rand_hex(8);

    // OpenTelemetry span (exported when OTEL_EXPORTER_OTLP_ENDPOINT is set).
    let mut otel_span: Option<opentelemetry::global::BoxedSpan> = None;
    if state.config.otel_enabled {
        use opentelemetry::trace::{Span as _, TraceContextExt as _, Tracer as _};
        let parent_sc = opentelemetry::trace::SpanContext::new(
            opentelemetry::trace::TraceId::from_hex(&trace_id)
                .unwrap_or(opentelemetry::trace::TraceId::INVALID),
            opentelemetry::trace::SpanId::from_hex(&span_id)
                .unwrap_or(opentelemetry::trace::SpanId::INVALID),
            opentelemetry::trace::TraceFlags::SAMPLED,
            false,
            opentelemetry::trace::TraceState::default(),
        );
        let cx = opentelemetry::Context::current().with_remote_span_context(parent_sc);
        let tracer = opentelemetry::global::tracer("linq");
        let mut s = tracer.start_with_context("http.request", &cx);
        s.set_attribute(opentelemetry::KeyValue::new("http.method", method.clone()));
        s.set_attribute(opentelemetry::KeyValue::new(
            "request_id",
            request_id.clone(),
        ));
        s.set_attribute(opentelemetry::KeyValue::new("service.name", "linq"));
        otel_span = Some(s);
    }
    let span = tracing::info_span!("http.request",
        service = "linq", version = metrics::version(),
        request_id = %request_id, trace_id = %trace_id, span_id = %span_id,
        http.method = %method, http.route = "", http.status_code = tracing::field::Empty,
        latency_ms = tracing::field::Empty);
    let resp = next.run(req).instrument(span.clone()).await;
    let elapsed = started.elapsed();
    let status = resp.status();
    let route = matched_before
        .or_else(|| {
            resp.extensions()
                .get::<MatchedPath>()
                .map(|m| m.as_str().to_string())
        })
        .unwrap_or_else(|| metrics::route_label(&path, None));
    span.record("http.route", tracing::field::display(&route));
    span.record("http.status_code", status.as_u16());
    span.record("latency_ms", elapsed.as_millis() as u64);
    // Probes and scrapes are counted on their own series so they cannot drown
    // real traffic in http_requests_total or skew the latency histogram.
    let is_probe = matches!(route.as_str(), "/healthz" | "/readyz" | "/metrics");
    if is_probe {
        state.metrics.observe_probe(&route);
    } else {
        state
            .metrics
            .observe_http(&method, &route, status.as_u16(), elapsed.as_secs_f64());
    }
    if status.as_u16() >= 400 {
        state
            .metrics
            .observe_http_error(&method, &route, status.as_u16());
    }
    if let Some(mut s) = otel_span.take() {
        use opentelemetry::trace::Span as _;
        s.set_attribute(opentelemetry::KeyValue::new("http.route", route.clone()));
        s.set_attribute(opentelemetry::KeyValue::new(
            "http.status_code",
            status.as_u16() as i64,
        ));
        s.set_attribute(opentelemetry::KeyValue::new(
            "http.latency_ms",
            elapsed.as_millis() as i64,
        ));
        s.end();
    }
    // No per-request INFO line: volume, latency and status live in the metrics
    // above. Only lines that need a human keep request/trace correlation.
    let latency_ms = elapsed.as_millis() as u64;
    if status.is_server_error() {
        tracing::error!(
            method = %method, route = %route, status = status.as_u16(), latency_ms,
            request_id = %request_id, trace_id = %trace_id, span_id = %span_id,
            service = "linq", version = metrics::version(), "request failed");
    } else if status.is_client_error() {
        tracing::warn!(
            method = %method, route = %route, status = status.as_u16(), latency_ms,
            request_id = %request_id, trace_id = %trace_id, span_id = %span_id,
            service = "linq", version = metrics::version(), "request rejected");
    }
    let mut resp = resp;
    if let Ok(v) = HeaderValue::from_str(&request_id) {
        resp.headers_mut().insert("X-Request-Id", v);
    }
    // Extension pages need the response exposed to read their Bearer-auth API
    // calls; only validated extension origins that authenticated get it.
    if has_bearer && path.starts_with("/api/") {
        if let Some(origin) = request_origin.as_deref() {
            if is_extension_origin(origin) {
                if let Ok(v) = HeaderValue::from_str(origin) {
                    resp.headers_mut().insert("Access-Control-Allow-Origin", v);
                    resp.headers_mut()
                        .append("Vary", HeaderValue::from_static("Origin"));
                }
            }
        }
    }
    apply_security_headers(&mut resp, &state, req_is_https);
    resp
}

async fn h_readyz(State(state): State<AppState>) -> impl IntoResponse {
    let res = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(&state.pool),
    )
    .await;
    match res {
        Ok(Ok(_)) => (StatusCode::OK, Json(serde_json::json!({"ready": true}))).into_response(),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"ready": false})),
        )
            .into_response(),
    }
}

async fn h_metrics(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = &state.config.metrics_token {
        let provided = auth::get_bearer(&headers).unwrap_or_default();
        if !constant_time_eq(&provided, token) {
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({"error":"unauthorized"})),
            )
                .into_response();
        }
    }
    let body = state
        .metrics
        .render(state.pool.num_idle(), state.pool.size());
    let mut resp = (StatusCode::OK, body).into_response();
    resp.headers_mut().insert(
        "Content-Type",
        HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
    );
    resp
}

fn healthcheck() -> i32 {
    use std::io::{Read, Write};
    let bind = std::env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:3000".to_string());
    let port: u16 = bind
        .rsplit(':')
        .next()
        .and_then(|p| p.trim_end_matches(']').parse().ok())
        .unwrap_or(3000);
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream =
        match std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(2)) {
            Ok(s) => s,
            Err(_) => return 1,
        };
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    if stream
        .write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .is_err()
    {
        return 1;
    }
    let mut buf = String::new();
    let _ = stream.read_to_string(&mut buf);
    if buf
        .lines()
        .next()
        .map(|l| l.contains(" 200 "))
        .unwrap_or(false)
    {
        0
    } else {
        1
    }
}

async fn wait_for_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("sigterm handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = term.recv() => {},
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

// ---------------- main ----------------
const OAUTH_CLIENT_USAGE: &str = "usage: linq oauth-client add --name <client> --redirect-uri <uri> [--redirect-uri <uri>] [--scope <scopes>]

Registers a confidential OAuth client for a hosted MCP client whose callback
cannot be registered dynamically (for example Gemini, whose callback contains
your own Google account id). Prints the client id and the client secret once;
only a hash of the secret is stored. Uses DATABASE_URL and applies pending
migrations, exactly like a normal start.";

/// Admin/operator CLI: pre-register a confidential client without a rebuild.
/// The secret is printed exactly once and never logged or stored in plain text.
async fn oauth_client_cli(args: &[String]) -> i32 {
    if args.first().map(|s| s.as_str()) != Some("add") {
        eprintln!("{}", OAUTH_CLIENT_USAGE);
        return 2;
    }
    let mut name: Option<String> = None;
    let mut scope = "openid profile email".to_string();
    let mut uris: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--name" => {
                name = args.get(i + 1).cloned();
                i += 2;
            }
            "--redirect-uri" => {
                if let Some(v) = args.get(i + 1) {
                    uris.push(v.trim().to_string());
                }
                i += 2;
            }
            "--scope" => {
                if let Some(v) = args.get(i + 1) {
                    scope = v.trim().to_string();
                }
                i += 2;
            }
            other => {
                eprintln!("unknown argument: {other}\n\n{}", OAUTH_CLIENT_USAGE);
                return 2;
            }
        }
    }
    if uris.is_empty() {
        eprintln!(
            "at least one --redirect-uri is required\n\n{}",
            OAUTH_CLIENT_USAGE
        );
        return 2;
    }
    for u in &uris {
        let ok = url::Url::parse(u)
            .map(|p| {
                !p.scheme().is_empty()
                    && (p.host_str().is_some()
                        || !matches!(p.scheme(), "http" | "https")
                        || u.starts_with("https://localhost"))
            })
            .unwrap_or(false);
        if !ok {
            eprintln!("invalid redirect uri: {u}");
            return 2;
        }
    }
    let cfg = Config::from_env();
    let pool = match db::init_pool(&cfg.database_url, false).await {
        Ok(p) => p,
        Err(e) => {
            eprintln!("database error: {}", e);
            return 1;
        }
    };
    let client_id = uuid::Uuid::new_v4().to_string();
    let secret = rand_str(48);
    let hash = sha256_hex(&secret);
    let r = sqlx::query("INSERT INTO oauth_clients (client_id, client_secret_hash, client_name, redirect_uris, grant_types, response_types, scope) VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(&client_id)
        .bind(&hash)
        .bind(name.as_deref())
        .bind(&uris)
        .bind(vec!["authorization_code".to_string(), "refresh_token".to_string()])
        .bind(vec!["code".to_string()])
        .bind(&scope)
        .execute(&pool)
        .await;
    if let Err(e) = r {
        eprintln!("could not register client: {}", e);
        return 1;
    }
    println!("client_id: {}", client_id);
    println!("client_secret: {}", secret);
    println!("redirect_uris: {}", uris.join(", "));
    println!("scope: {}", scope);
    println!();
    println!("Paste the id and secret into the client now. Only a hash is stored, so the secret cannot be shown again.");
    0
}

#[tokio::main]
async fn main() {
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        std::process::exit(healthcheck());
    }
    if std::env::args().nth(1).as_deref() == Some("oauth-client") {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(oauth_client_cli(&rest).await);
    }
    let config = Config::from_env();
    if let Err(e) = config.validate_startup() {
        eprintln!("[linq] startup configuration error: {}", e);
        std::process::exit(1);
    }
    let otel = observability::init_tracing(&config.log_format);
    let bind = config.bind_addr.clone();
    tracing::info!(bind = %bind, public_origin = %config.public_origin, service = "linq", version = metrics::version(), "starting linq");
    let disable_auth = config.disable_auth;
    let pool = match db::init_pool(&config.database_url, disable_auth).await {
        Ok(p) => p,
        Err(e) => {
            tracing::error!(error = %e, "db init failed");
            eprintln!("[linq] db init failed: {}", e);
            std::process::exit(1);
        }
    };
    let state = AppState::new(pool, config);
    let import_body_limit = state.config.import_max_file_bytes;
    let main_routes = Router::new()
        .route("/healthz", get(|| async { (StatusCode::OK, "ok") }))
        .route("/readyz", get(h_readyz))
        .route("/metrics", get(h_metrics))
        .route("/robots.txt", get(h_robots))
        .route("/api/healthz", get(|| async { (StatusCode::OK, Json(serde_json::json!({"ok": true}))) }))
        .route("/auth/login", get(h_auth_login))
        .route("/auth/callback", get(h_auth_callback))
        .route("/auth/logout", get(h_auth_logout))
        .route("/oauth/register", post(h_oauth_register))
        .route("/oauth/authorize", get(h_oauth_authorize).post(h_oauth_consent_post))
        .route("/oauth/callback", get(h_oauth_callback))
        .route("/oauth/token", post(h_oauth_token))
        .route("/.well-known/oauth-protected-resource", get(h_wk_protected_resource))
        .route("/.well-known/oauth-protected-resource/mcp", get(h_wk_protected_resource))
        .route("/.well-known/oauth-authorization-server", get(h_wk_auth_server))
        .route("/.well-known/openid-configuration", get(h_wk_openid))
        .route("/api/me", get(api::h_me).patch(api::h_update_me))
        .route("/api/extension/connect", post(api::h_extension_connect))
        .route("/api/users", get(api::h_users))
        .route("/api/items", get(api::h_list_items).post(api::h_create_item))
        .route("/api/items/quick", post(api::h_quick_create))
        .route("/api/items/move", post(api::h_bulk_move_items))
        .route("/api/items/reading-list", post(api::h_set_reading_list))
        .route("/api/items/{id}", get(api::h_get_item).patch(api::h_update_item).delete(api::h_delete_item))
        .route("/api/items/{id}/links", post(api::h_add_link))
        .route("/api/items/{id}/links/{link_id}", axum::routing::delete(api::h_delete_link))
        .route(
            "/api/items/{id}/links/{link_id}/preview",
            get(api::h_link_preview_image).post(api::h_link_preview_fetch),
        )
        .route(
            "/api/items/{id}/links/{link_id}/favicon",
            get(imports::h_link_favicon),
        )
        .route("/api/folders", get(api::h_list_folders).post(api::h_create_folder))
        .route("/api/folders/reorder", post(api::h_reorder_folders))
        .route(
            "/api/folders/{id}",
            axum::routing::patch(api::h_update_folder)
                .delete(api::h_delete_folder),
        )
        .route("/api/tags", get(api::h_list_tags).post(api::h_create_tag))
        .route("/api/recent", get(api::h_recent).post(api::h_record_recent))
        .route("/api/search", get(api::h_search))
        .route("/api/link-title", get(api::h_link_title))
        .route("/api/autocomplete", get(api::h_autocomplete))
        .route("/api/stats", get(api::h_stats))
        .route("/api/version", get(api::h_version))
        .route("/mcp", post(mcp::handle_mcp).get(|| async { (StatusCode::OK, Json(serde_json::json!({"name":"linq-mcp","version": metrics::version(),"protocol":"streamable-http","tools":["list_items","search_items","get_item","create_item","quick_create","update_item","delete_item","add_link","list_folders","create_folder","update_folder","reorder_folders","move_items","list_reading_list","add_to_reading_list","remove_from_reading_list","list_tags","get_stats"]}))) }))
        .route("/", get(h_static))
        .route("/{*path}", get(h_static))
        .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024))
        .layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            std::time::Duration::from_secs(30),
        ));

    // Import uploads and commits use their own body limit and a longer timeout;
    // exports stream and must not be cut off by the 30s JSON request timeout.
    let import_routes = Router::new()
        .route("/api/imports", post(imports::h_import_upload))
        .route("/api/imports/current", get(imports::h_import_current))
        .route(
            "/api/imports/{id}",
            get(imports::h_import_get).delete(imports::h_import_cancel),
        )
        .route("/api/imports/{id}/commit", post(imports::h_import_commit))
        .layer(axum::extract::DefaultBodyLimit::max(import_body_limit))
        .layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            std::time::Duration::from_secs(120),
        ));

    let export_routes = Router::new()
        .route("/api/export/netscape", get(export::h_export_netscape))
        .route("/api/export/archive", get(export::h_export_archive));

    let app = main_routes
        .merge(import_routes)
        .merge(export_routes)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ))
        // The library payload is JSON and dominated by repeated field names, so
        // gzip takes /api/items from ~780 KB to tens of KB on the wire.
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            observability_middleware,
        ))
        .with_state(state.clone());
    jobs::spawn_workers(state);
    let listener = match tokio::net::TcpListener::bind(&bind).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(error = %e, bind = %bind, "bind failed");
            std::process::exit(1);
        }
    };
    tracing::info!(bind = %bind, "listening");
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(wait_for_signal());
    if let Err(e) = server.await {
        tracing::error!(error = %e, "server failed");
    }
    otel.shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redirect_allowlist_rules() {
        let none: Vec<String> = vec![];
        assert!(redirect_uri_allowed(
            "http://127.0.0.1:8912/callback",
            &none
        ));
        assert!(redirect_uri_allowed(
            "http://localhost:3000/callback",
            &none
        ));
        assert!(redirect_uri_allowed("http://[::1]:8080/cb", &none));
        assert!(redirect_uri_allowed("https://localhost/callback", &none));
        assert!(redirect_uri_allowed("cursor://auth/callback", &none));
        assert!(redirect_uri_allowed(
            "https://claude.ai/api/mcp/auth_callback",
            &none
        ));
        // The built-in callback is exact: no other claude.ai path or host is trusted.
        assert!(!redirect_uri_allowed(
            "https://claude.ai/api/mcp/other_callback",
            &none
        ));
        assert!(!redirect_uri_allowed(
            "https://claude.ai.evil.example/api/mcp/auth_callback",
            &none
        ));
        assert!(!redirect_uri_allowed(
            "https://evil.example/https://claude.ai/api/mcp/auth_callback",
            &none
        ));
        assert!(!redirect_uri_allowed(
            "https://evil.example.com/callback",
            &none
        ));
        assert!(!redirect_uri_allowed(
            "http://evil.example.com/callback",
            &none
        ));
        assert!(!redirect_uri_allowed(
            "https://127.0.0.1.example.com/cb",
            &none
        ));
        let allowed = vec!["https://app.example.com".to_string()];
        assert!(redirect_uri_allowed(
            "https://app.example.com/callback",
            &allowed
        ));
        assert!(!redirect_uri_allowed(
            "https://app.example.com.evil.com/callback",
            &allowed
        ));
        assert!(!redirect_uri_allowed("not a uri", &none));
    }
    #[test]
    fn mutating_origin_rules_allow_extension_bearer_only() {
        let public = "https://linq.example.com";
        // Same-origin browser requests
        assert!(mutating_api_origin_allowed(
            public,
            "linq.example.com",
            public,
            false
        ));
        assert!(mutating_api_origin_allowed(
            "https://internal",
            "internal",
            public,
            false
        ));
        // Cross-site pages are rejected
        assert!(!mutating_api_origin_allowed(
            "https://evil.example.com",
            "linq.example.com",
            public,
            false
        ));
        // Extension origins are accepted only alongside a Bearer token
        assert!(mutating_api_origin_allowed(
            "safari-web-extension://abc",
            "linq.example.com",
            public,
            true
        ));
        assert!(mutating_api_origin_allowed(
            "chrome-extension://abc",
            "linq.example.com",
            public,
            true
        ));
        assert!(mutating_api_origin_allowed(
            "moz-extension://abc",
            "linq.example.com",
            public,
            true
        ));
        // Opaque/sandboxed origins stay rejected even with a Bearer token.
        assert!(!mutating_api_origin_allowed(
            "null",
            "linq.example.com",
            public,
            true
        ));
        assert!(!mutating_api_origin_allowed(
            "safari-web-extension://abc",
            "linq.example.com",
            public,
            false
        ));
        assert!(!mutating_api_origin_allowed(
            "null",
            "linq.example.com",
            public,
            false
        ));
        assert!(!mutating_api_origin_allowed(
            "https://evil.example.com",
            "linq.example.com",
            public,
            true
        ));
        // Extension ids cannot smuggle a path or arbitrary suffix.
        assert!(!mutating_api_origin_allowed(
            "safari-web-extension://abc/path",
            "linq.example.com",
            public,
            true
        ));
        assert!(!mutating_api_origin_allowed(
            "safari-web-extension://",
            "linq.example.com",
            public,
            true
        ));
    }
    #[test]
    fn extension_origin_and_preflight_rules() {
        assert!(is_extension_origin(
            "safari-web-extension://e0b5d7c7-c079-484b-8825-44d261383cb6"
        ));
        assert!(is_extension_origin("chrome-extension://abcdef"));
        assert!(is_extension_origin("moz-extension://abc-123"));
        assert!(!is_extension_origin("safari-web-extension://abc/"));
        assert!(!is_extension_origin("https://linq.example.com"));
        assert!(!is_extension_origin("null"));
        assert!(extension_preflight_allowed(
            Some("POST"),
            Some("authorization, content-type")
        ));
        assert!(extension_preflight_allowed(Some("DELETE"), None));
        assert!(!extension_preflight_allowed(Some("PUT"), None));
        assert!(!extension_preflight_allowed(None, None));
        assert!(!extension_preflight_allowed(
            Some("POST"),
            Some("authorization, x-evil")
        ));
    }
    #[test]
    fn csrf_compare() {
        assert!(constant_time_eq("abc123", "abc123"));
        assert!(!constant_time_eq("abc123", "abc124"));
        assert!(!constant_time_eq("abc", "abcd"));
    }
    #[test]
    fn html_escape_works() {
        assert_eq!(
            html_escape("<script>\"x\"</script>"),
            "&lt;script&gt;&quot;x&quot;&lt;/script&gt;"
        );
    }
}
