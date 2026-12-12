use axum::{http::{HeaderMap, Request}, response::{IntoResponse, Response}, Json};
use jsonwebtoken::{DecodingKey, Validation, decode, get_current_timestamp};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

use crate::config::Config;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionClaims {
    pub sub: String,
    pub email: String,
    pub user_id: Uuid,
    pub exp: usize,
    pub iss: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OidcClaims {
    pub sub: String,
    pub email: Option<String>,
    pub name: Option<String>,
    pub given_name: Option<String>,
    pub family_name: Option<String>,
    pub preferred_username: Option<String>,
    pub picture: Option<String>,
    pub email_verified: Option<bool>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: Uuid,
    pub effective_user_id: Uuid,
    pub oidc_sub: String,
    pub email: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
    pub can_impersonate: bool,
    pub impersonating: Option<String>,
    pub via: String,
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<Config>,
    pub jwks_cache: Arc<RwLock<Option<(String, Vec<jsonwebtoken::jwk::Jwk>)>>>, // (jwks_uri, keys)
    pub discovery_cache: Arc<RwLock<Option<(String, serde_json::Value)>>>, // (issuer, json)
}

impl AppState {
    pub fn new(pool: PgPool, config: Config) -> Self {
        Self { pool, config: Arc::new(config), jwks_cache: Arc::new(RwLock::new(None)), discovery_cache: Arc::new(RwLock::new(None)) }
    }
    pub async fn discovery(&self) -> Option<serde_json::Value> {
        let issuer = self.config.server_issuer()?;
        let issuer_norm = issuer.trim_end_matches('/').to_string();
        {
            let c = self.discovery_cache.read().await;
            if let Some((k, v)) = &*c { if *k == issuer_norm { return Some(v.clone()); } }
        }
        let url = format!("{}/.well-known/openid-configuration", issuer_norm);
        let client = reqwest::Client::new();
        let mut req = client.get(&url);
        if let Some(h) = self.config.host_override() { req = req.header("host", h); }
        if let Ok(resp) = req.send().await {
            if let Ok(json) = resp.json::<serde_json::Value>().await {
                let mut c = self.discovery_cache.write().await;
                *c = Some((issuer_norm, json.clone()));
                return Some(json);
            }
        }
        None
    }
    pub async fn jwks(&self) -> Option<Vec<jsonwebtoken::jwk::Jwk>> {
        let disc = self.discovery().await?;
        let jwks_uri = disc.get("jwks_uri")?.as_str()?.to_string();
        {
            let c = self.jwks_cache.read().await;
            if let Some((k, keys)) = &*c { if *k == jwks_uri { return Some(keys.clone()); } }
        }
        // Rewrite external jwks_uri to internal server URL when inside Docker.
        let fetch_url = self.config.rewrite_to_server(&jwks_uri);
        let client = reqwest::Client::new();
        let mut req = client.get(&fetch_url);
        if let Some(h) = self.config.host_override() { req = req.header("host", h); }
        if let Ok(resp) = req.send().await {
            if let Ok(val) = resp.json::<serde_json::Value>().await {
                if let Some(keys) = val.get("keys").and_then(|k| k.as_array()) {
                    let mut jwks = Vec::new();
                    for k in keys {
                        if let Ok(jwk) = serde_json::from_value::<jsonwebtoken::jwk::Jwk>(k.clone()) { jwks.push(jwk); }
                    }
                    let mut c = self.jwks_cache.write().await;
                    *c = Some((jwks_uri, jwks.clone()));
                    return Some(jwks);
                }
            }
        }
        None
    }
    pub async fn invalidate_jwks(&self) { *self.jwks_cache.write().await = None; }
}

pub fn issue_session(config: &Config, user_id: Uuid, sub: &str, email: &str) -> String {
    let exp = (chrono::Utc::now().timestamp() + 24 * 3600) as usize;
    let claims = SessionClaims { sub: sub.to_string(), email: email.to_string(), user_id, exp, iss: "homepage".to_string() };
    let key = jsonwebtoken::EncodingKey::from_secret(config.session_secret.as_bytes());
    jsonwebtoken::encode(&jsonwebtoken::Header::default(), &claims, &key).expect("sign session")
}

pub fn parse_session(config: &Config, token: &str) -> Option<SessionClaims> {
    let key = jsonwebtoken::DecodingKey::from_secret(config.session_secret.as_bytes());
    let mut v = Validation::new(jsonwebtoken::Algorithm::HS256);
    v.validate_exp = true;
    decode::<SessionClaims>(token, &key, &v).ok().map(|d| d.claims)
}

pub fn session_cookie(config: &Config, token: &str) -> String {
    let mut c = cookie::Cookie::new("homepage_session", token.to_string());
    c.set_path("/");
    c.set_http_only(true);
    c.set_same_site(cookie::SameSite::Lax);
    if config.cookie_secure { c.set_secure(true); }
    c.set_max_age(cookie::time::Duration::hours(24));
    c.to_string()
}
pub fn clear_cookie(config: &Config) -> String {
    let mut c = cookie::Cookie::new("homepage_session", "");
    c.set_path("/"); c.set_http_only(true); c.set_same_site(cookie::SameSite::Lax);
    if config.cookie_secure { c.set_secure(true); }
    c.set_max_age(cookie::time::Duration::seconds(0));
    c.to_string()
}
pub fn get_session_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get("cookie")?.to_str().ok()?;
    for part in raw.split(';') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("homepage_session=") { return Some(rest.trim().to_string()); }
    }
    None
}
pub fn get_bearer(headers: &HeaderMap) -> Option<String> {
    let h = headers.get("authorization")?.to_str().ok()?;
    let h = h.trim();
    if h.to_lowercase().starts_with("bearer ") { Some(h[7..].trim().to_string()) } else { None }
}

pub fn claims_can_impersonate(c: &OidcClaims, admin_emails: &[String]) -> bool {
    if let Some(email) = &c.email { if admin_emails.contains(&email.to_lowercase()) { return true; } }
    let mut checks = Vec::new();
    if let Some(v) = c.extra.get("roles") { checks.push(v.clone()); }
    if let Some(v) = c.extra.get("permissions") { checks.push(v.clone()); }
    if let Some(v) = c.extra.get("urn:zitadel:iam:org:project:roles") { checks.push(v.clone()); }
    if let Some(v) = c.extra.get("zitadel:iam:login:policies") { checks.push(v.clone()); }
    if let Some(v) = c.extra.get("groups") { checks.push(v.clone()); }
    let s = serde_json::to_string(&checks).unwrap_or_default().to_lowercase();
    s.contains("admin") || s.contains("impersonate")
}

pub async fn upsert_user(pool: &PgPool, config: &Config, sub: &str, email: &str, display_name: Option<String>, picture: Option<String>, is_admin_from_claim: bool) -> Uuid {
    let is_admin = is_admin_from_claim || config.admin_emails.contains(&email.to_lowercase());
    let display_name = display_name.or_else(|| Some(email.split('@').next().unwrap_or("user").to_string()));
    let row: Option<Uuid> = sqlx::query_scalar(r#"
        INSERT INTO users (id, oidc_sub, email, display_name, avatar_url, is_admin)
        VALUES (gen_random_uuid(), $1, $2, $3, $4, $5)
        ON CONFLICT (oidc_sub) DO UPDATE SET email=excluded.email, display_name=excluded.display_name,
          avatar_url=coalesce(excluded.avatar_url, users.avatar_url), updated_at=now(), last_seen_at=now(),
          is_admin=users.is_admin OR excluded.is_admin
        RETURNING id
    "#).bind(sub).bind(email).bind(display_name).bind(picture).bind(is_admin).fetch_optional(pool).await.ok().flatten();
    if let Some(id) = row {
        // ensure default folder
        let _ = sqlx::query(r#"
            INSERT INTO folders (id, owner_id, name, is_default, sort_order) VALUES (gen_random_uuid(), $1, 'Home', true, 0)
            ON CONFLICT (owner_id, name) DO NOTHING
        "#).bind(id).execute(pool).await;
        return id;
    }
    // fallback (should not happen)
    let id = sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE oidc_sub=$1").bind(sub).fetch_one(pool).await.unwrap();
    id
}

pub async fn default_folder_id(pool: &PgPool, user_id: Uuid) -> Option<Uuid> {
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM folders WHERE owner_id=$1 AND is_default=true ORDER BY sort_order LIMIT 1").bind(user_id).fetch_optional(pool).await.ok().flatten()
}
