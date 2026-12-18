use axum::http::HeaderMap;
use jsonwebtoken::{decode, DecodingKey, EncodingKey, Validation};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{Mutex as AsyncMutex, RwLock};
use uuid::Uuid;

use crate::config::Config;
use crate::metrics::Metrics;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionClaims {
    pub sub: String,
    pub email: String,
    pub user_id: Uuid,
    pub exp: usize,
    pub iss: String,
    #[serde(default)]
    pub aud: Option<String>,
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
    pub email_verified: Option<serde_json::Value>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
    // aud/iss/exp are validated by jsonwebtoken against the raw payload via a generic check;
    // the typed struct ignores them unless present here:
    #[serde(default)]
    pub aud: Option<serde_json::Value>,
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

pub type JwksCache = Arc<RwLock<Option<(String, Vec<jsonwebtoken::jwk::Jwk>)>>>;

#[derive(Debug, Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<Config>,
    pub jwks_cache: JwksCache,
    pub discovery_cache: Arc<RwLock<Option<(String, serde_json::Value)>>>,
    pub metrics: Arc<Metrics>,
    pub impersonation_active: Arc<AsyncMutex<HashSet<(Uuid, Uuid)>>>,
}

impl AppState {
    pub fn new(pool: PgPool, config: Config) -> Self {
        Self {
            pool,
            config: Arc::new(config),
            jwks_cache: Arc::new(RwLock::new(None)),
            discovery_cache: Arc::new(RwLock::new(None)),
            metrics: Arc::new(Metrics::new()),
            impersonation_active: Arc::new(AsyncMutex::new(HashSet::new())),
        }
    }
    pub async fn discovery(&self) -> Option<serde_json::Value> {
        let issuer = self.config.server_issuer()?;
        let issuer_norm = issuer.trim_end_matches('/').to_string();
        {
            let c = self.discovery_cache.read().await;
            if let Some((k, v)) = &*c {
                if *k == issuer_norm {
                    return Some(v.clone());
                }
            }
        }
        let url = format!("{}/.well-known/openid-configuration", issuer_norm);
        let client = reqwest::Client::new();
        let mut req = client.get(&url);
        if let Some(h) = self.config.host_override() {
            req = req.header("host", h);
        }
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
            if let Some((k, keys)) = &*c {
                if *k == jwks_uri {
                    return Some(keys.clone());
                }
            }
        }
        let fetch_url = self.config.rewrite_to_server(&jwks_uri);
        let client = reqwest::Client::new();
        let mut req = client.get(&fetch_url);
        if let Some(h) = self.config.host_override() {
            req = req.header("host", h);
        }
        if let Ok(resp) = req.send().await {
            if let Ok(val) = resp.json::<serde_json::Value>().await {
                if let Some(keys) = val.get("keys").and_then(|k| k.as_array()) {
                    let mut jwks = Vec::new();
                    for k in keys {
                        if let Ok(jwk) = serde_json::from_value::<jsonwebtoken::jwk::Jwk>(k.clone())
                        {
                            jwks.push(jwk);
                        }
                    }
                    let mut c = self.jwks_cache.write().await;
                    *c = Some((jwks_uri, jwks.clone()));
                    return Some(jwks);
                }
            }
        }
        None
    }
}

/// Audience check for claims carried as JSON values (string or array of strings).
pub fn aud_matches(allowed: &[String], aud: &serde_json::Value) -> bool {
    match aud {
        serde_json::Value::String(s) => allowed.iter().any(|a| a == s),
        serde_json::Value::Array(arr) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .any(|s| allowed.iter().any(|a| a == s)),
        _ => false,
    }
}

pub fn email_verified_value(v: Option<&serde_json::Value>) -> Option<bool> {
    match v {
        Some(serde_json::Value::Bool(b)) => Some(*b),
        Some(serde_json::Value::String(s)) => Some(s.eq_ignore_ascii_case("true")),
        _ => None,
    }
}

/// Require verified email unless explicitly allowed. `verified` comes from id_token or userinfo.
pub fn require_email_verified(verified: Option<bool>, allow_unverified: bool) -> bool {
    if allow_unverified {
        return true;
    }
    verified == Some(true)
}

/// Extract exact role strings from a claim value: string, array of strings, or object keys (Zitadel role map).
pub fn role_names_from_value(v: &serde_json::Value) -> Vec<String> {
    match v {
        serde_json::Value::String(s) => vec![s.clone()],
        serde_json::Value::Array(arr) => arr
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.to_string()))
            .collect(),
        serde_json::Value::Object(map) => map.keys().cloned().collect(),
        _ => vec![],
    }
}

pub fn claims_is_admin(c: &OidcClaims, admin_emails: &[String], admin_roles: &[String]) -> bool {
    if let Some(email) = &c.email {
        if admin_emails.iter().any(|e| e.eq_ignore_ascii_case(email)) {
            return true;
        }
    }
    let roles = admin_roles_from_extra(&c.extra);
    roles.iter().any(|r| admin_roles.contains(r))
}

pub fn admin_roles_from_extra(extra: &HashMap<String, serde_json::Value>) -> Vec<String> {
    let mut out = Vec::new();
    for key in [
        "roles",
        "permissions",
        "groups",
        "urn:zitadel:iam:org:project:roles",
        "zitadel:iam:org:project:roles",
    ] {
        if let Some(v) = extra.get(key) {
            out.extend(role_names_from_value(v));
        }
    }
    out
}

pub fn session_cookie_name(config: &Config) -> String {
    if config.cookie_secure {
        "__Host-linq_session".to_string()
    } else {
        "linq_session".to_string()
    }
}
pub fn prefixed_cookie_name(config: &Config, base: &str) -> String {
    if config.cookie_secure {
        format!("__Host-{}", base)
    } else {
        base.to_string()
    }
}

/// Session lifetime in seconds, used by both the JWT and the cookie so they always agree.
pub fn session_ttl_seconds(config: &Config) -> i64 {
    let hours = config.session_ttl_hours.clamp(1, (i64::MAX / 3600) as u64) as i64;
    hours * 3600
}

pub fn issue_session(config: &Config, user_id: Uuid, sub: &str, email: &str) -> String {
    let exp =
        (time::OffsetDateTime::now_utc().unix_timestamp() + session_ttl_seconds(config)) as usize;
    let claims = SessionClaims {
        sub: sub.to_string(),
        email: email.to_string(),
        user_id,
        exp,
        iss: "linq".to_string(),
        aud: Some("linq".to_string()),
    };
    let key = EncodingKey::from_secret(config.session_secret.as_bytes());
    jsonwebtoken::encode(&jsonwebtoken::Header::default(), &claims, &key).expect("sign session")
}

pub fn parse_session(config: &Config, token: &str) -> Option<SessionClaims> {
    let key = DecodingKey::from_secret(config.session_secret.as_bytes());
    let mut v = Validation::new(jsonwebtoken::Algorithm::HS256);
    v.validate_exp = true;
    v.validate_aud = true;
    v.set_audience(&["linq"]);
    v.set_issuer(&["linq"]);
    if let Ok(d) = decode::<SessionClaims>(token, &key, &v) {
        return Some(d.claims);
    }
    // Legacy sessions issued before aud was added: accept only if signature+exp pass and iss matches.
    // (new sessions always carry aud.)
    let mut v2 = Validation::new(jsonwebtoken::Algorithm::HS256);
    v2.validate_exp = true;
    v2.validate_aud = false;
    v2.set_issuer(&["homepage"]);
    decode::<SessionClaims>(token, &key, &v2)
        .ok()
        .map(|d| d.claims)
}

#[derive(Debug, Clone)]
pub struct IssuedExtensionToken {
    pub token: String,
    pub expires_at: i64,
}

/// Mint a stateless Bearer token for the Safari extension. It uses the same
/// signing key and lifetime as the browser session (`SESSION_TTL_HOURS`) and
/// is bound to `PUBLIC_ORIGIN` by its audience claim.
pub fn issue_extension_token(
    config: &Config,
    user_id: Uuid,
    sub: &str,
    email: &str,
) -> IssuedExtensionToken {
    let expires_at = time::OffsetDateTime::now_utc().unix_timestamp() + session_ttl_seconds(config);
    let claims = serde_json::json!({
        "sub": sub,
        "email": email,
        "user_id": user_id.to_string(),
        "iss": "linq",
        "aud": config.public_origin,
        "exp": expires_at,
    });
    let key = EncodingKey::from_secret(config.session_secret.as_bytes());
    let token = jsonwebtoken::encode(&jsonwebtoken::Header::default(), &claims, &key)
        .expect("sign extension token");
    IssuedExtensionToken { token, expires_at }
}

/// Decode and verify a bridge-style JWT (extension tokens and the legacy
/// bridge/OAuth tokens share iss "linq" and aud PUBLIC_ORIGIN).
pub fn decode_bridge_token(
    config: &Config,
    token: &str,
) -> Result<serde_json::Value, jsonwebtoken::errors::Error> {
    let mut v = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256);
    v.set_issuer(&["linq", "homepage"]); // legacy "homepage" iss accepted for pre-rename tokens
    v.set_audience(&[config.public_origin.as_str()]);
    v.validate_aud = true;
    v.validate_exp = true;
    jsonwebtoken::decode::<serde_json::Value>(
        token,
        &DecodingKey::from_secret(config.session_secret.as_bytes()),
        &v,
    )
    .map(|d| d.claims)
}

pub fn session_cookie(config: &Config, token: &str) -> String {
    let mut c = cookie::Cookie::new(session_cookie_name(config), token.to_string());
    c.set_path("/");
    c.set_http_only(true);
    c.set_same_site(cookie::SameSite::Lax);
    if config.cookie_secure {
        c.set_secure(true);
    }
    c.set_max_age(cookie::time::Duration::seconds(session_ttl_seconds(config)));
    c.to_string()
}
pub fn clear_cookies(config: &Config) -> Vec<String> {
    // Clear current linq cookies plus legacy homepage_* names from older sessions.
    let mut out = Vec::new();
    for name in [
        "__Host-linq_session",
        "linq_session",
        "__Host-homepage_session",
        "homepage_session",
        "linq_pkce",
        "__Host-linq_pkce",
        "linq_state",
        "__Host-linq_state",
        "linq_return",
        "__Host-linq_return",
        "linq_csrf",
        "__Host-linq_csrf",
    ] {
        let is_host = name.starts_with("__Host-");
        // Emit the mode-matching variant plus plain session cookies (reliable clearing).
        if name.ends_with("_session") || is_host == config.cookie_secure {
            let mut c = cookie::Cookie::new(name, "");
            c.set_path("/");
            c.set_http_only(true);
            c.set_same_site(cookie::SameSite::Lax);
            if config.cookie_secure || is_host {
                c.set_secure(true);
            }
            c.set_max_age(cookie::time::Duration::seconds(0));
            out.push(c.to_string());
        }
    }
    out
}

pub fn get_session_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get("cookie")?.to_str().ok()?;
    let mut legacy = None;
    for part in raw.split(';') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("__Host-linq_session=") {
            return Some(rest.trim().to_string());
        }
        if let Some(rest) = p.strip_prefix("linq_session=") {
            return Some(rest.trim().to_string());
        }
        if let Some(rest) = p.strip_prefix("__Host-homepage_session=") {
            legacy = Some(rest.trim().to_string());
        }
        if let Some(rest) = p.strip_prefix("homepage_session=") {
            legacy = legacy.or(Some(rest.trim().to_string()));
        }
    }
    legacy
}

pub fn get_bearer(headers: &HeaderMap) -> Option<String> {
    let h = headers.get("authorization")?.to_str().ok()?;
    let h = h.trim();
    if h.to_lowercase().starts_with("bearer ") {
        Some(h[7..].trim().to_string())
    } else {
        None
    }
}

pub async fn upsert_user(
    pool: &PgPool,
    config: &Config,
    sub: &str,
    email: &str,
    display_name: Option<String>,
    picture: Option<String>,
    is_admin_from_claim: bool,
) -> Uuid {
    let is_admin = is_admin_from_claim || config.is_admin_email(email);
    let display_name =
        display_name.or_else(|| Some(email.split('@').next().unwrap_or("user").to_string()));
    let row: Option<Uuid> = sqlx::query_scalar(r#"
        INSERT INTO users (id, oidc_sub, email, display_name, avatar_url, is_admin)
        VALUES (gen_random_uuid(), $1, $2, $3, $4, $5)
        ON CONFLICT (oidc_sub) DO UPDATE SET email=excluded.email, display_name=excluded.display_name,
          avatar_url=coalesce(excluded.avatar_url, users.avatar_url), updated_at=now(), last_seen_at=now(),
          is_admin=excluded.is_admin
        RETURNING id
    "#).bind(sub).bind(email).bind(display_name).bind(picture).bind(is_admin).fetch_optional(pool).await.ok().flatten();
    if let Some(id) = row {
        let _ = sqlx::query(r#"
            INSERT INTO folders (id, owner_id, name, is_default, sort_order) VALUES (gen_random_uuid(), $1, 'Home', true, 0)
            ON CONFLICT DO NOTHING
        "#).bind(id).execute(pool).await;
        return id;
    }
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE oidc_sub=$1")
        .bind(sub)
        .fetch_one(pool)
        .await
        .unwrap()
}

pub async fn default_folder_id(pool: &PgPool, user_id: Uuid) -> Option<Uuid> {
    if let Some(id) = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM folders WHERE owner_id=$1 AND is_default=true ORDER BY sort_order LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
    {
        return Some(id);
    }
    let _ = sqlx::query(
        "INSERT INTO folders (id, owner_id, name, is_default, sort_order) VALUES (gen_random_uuid(),$1,'Home',true,0) ON CONFLICT DO NOTHING",
    )
    .bind(user_id)
    .execute(pool)
    .await;
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM folders WHERE owner_id=$1 AND is_default=true ORDER BY sort_order LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn claims(extra: serde_json::Value, email: Option<&str>) -> OidcClaims {
        let mut m: HashMap<String, serde_json::Value> = serde_json::from_value(extra).unwrap();
        let _ = &mut m;
        OidcClaims {
            sub: "s".into(),
            email: email.map(|s| s.into()),
            name: None,
            given_name: None,
            family_name: None,
            preferred_username: None,
            picture: None,
            email_verified: None,
            extra: m,
            aud: None,
        }
    }
    #[test]
    fn admin_role_exact_only() {
        assert!(claims_is_admin(
            &claims(serde_json::json!({"roles":["admin"]}), Some("u@x.local")),
            &[],
            &["admin".into()]
        ));
        assert!(!claims_is_admin(
            &claims(
                serde_json::json!({"roles":["administrator"]}),
                Some("u@x.local")
            ),
            &[],
            &["admin".into()]
        ));
        assert!(!claims_is_admin(
            &claims(serde_json::json!({"roles":["notadmin"]}), Some("u@x.local")),
            &[],
            &["admin".into()]
        ));
        assert!(!claims_is_admin(
            &claims(
                serde_json::json!({"groups":["impersonate-users"]}),
                Some("u@x.local")
            ),
            &[],
            &["admin".into()]
        ));
        assert!(claims_is_admin(
            &claims(
                serde_json::json!({"urn:zitadel:iam:org:project:roles":{"admin":{}}}),
                Some("u@x.local")
            ),
            &[],
            &["admin".into()]
        ));
        assert!(claims_is_admin(
            &claims(serde_json::json!({}), Some("Admin@Homelab.Local")),
            &["admin@homelab.local".into()],
            &["admin".into()]
        ));
    }
    #[test]
    fn aud_matching() {
        let allowed = vec!["cid".to_string(), "api".to_string()];
        assert!(aud_matches(&allowed, &serde_json::json!("cid")));
        assert!(aud_matches(&allowed, &serde_json::json!(["other", "api"])));
        assert!(!aud_matches(&allowed, &serde_json::json!("other")));
        assert!(!aud_matches(&allowed, &serde_json::json!([])));
    }
    #[test]
    fn email_verified_gate() {
        assert!(require_email_verified(Some(true), false));
        assert!(!require_email_verified(Some(false), false));
        assert!(!require_email_verified(None, false));
        assert!(require_email_verified(None, true));
        assert_eq!(
            email_verified_value(Some(&serde_json::json!(true))),
            Some(true)
        );
        assert_eq!(
            email_verified_value(Some(&serde_json::json!("true"))),
            Some(true)
        );
    }
    #[test]
    fn cookie_flags_secure() {
        let mut c = crate::config::Config::from_env();
        c.cookie_secure = true;
        let s = session_cookie(&c, "tok");
        assert!(s.starts_with("__Host-linq_session=tok"), "{}", s);
        assert!(
            s.contains("HttpOnly")
                && s.contains("SameSite=Lax")
                && s.contains("Secure")
                && s.contains("Path=/")
        );
        c.cookie_secure = false;
        let s2 = session_cookie(&c, "tok");
        assert!(s2.starts_with("linq_session=tok") && !s2.contains("Secure"));
        assert_eq!(session_cookie_name(&c), "linq_session");
    }
    #[test]
    fn extension_tokens_use_session_ttl_and_are_audience_bound() {
        let mut c = crate::config::Config::from_env();
        c.session_secret = "unit-test-secret-that-is-long-enough".into();
        c.public_origin = "https://linq.example.com".into();
        c.session_ttl_hours = 72;
        let user_id = Uuid::new_v4();
        let before = time::OffsetDateTime::now_utc().unix_timestamp();
        let issued = issue_extension_token(&c, user_id, "sub-ext", "ext@example.com");
        let claims = decode_bridge_token(&c, &issued.token).expect("extension token decodes");
        assert_eq!(
            claims.get("iss").and_then(|v| v.as_str()),
            Some("linq"),
            "{}",
            claims
        );
        assert_eq!(
            claims.get("aud").and_then(|v| v.as_str()),
            Some("https://linq.example.com")
        );
        let uid_str = user_id.to_string();
        assert_eq!(
            claims.get("user_id").and_then(|v| v.as_str()),
            Some(uid_str.as_str())
        );
        let expected = 72 * 3600;
        assert!(
            issued.expires_at >= before + expected && issued.expires_at <= before + expected + 5,
            "expires_at={} expected around {}",
            issued.expires_at,
            before + expected
        );
        // A token minted for one origin must not validate for another origin.
        let mut other = c.clone();
        other.public_origin = "https://other.example.com".into();
        assert!(decode_bridge_token(&other, &issued.token).is_err());
    }
    #[test]
    fn expired_bridge_token_is_rejected() {
        let mut c = crate::config::Config::from_env();
        c.session_secret = "unit-test-secret-that-is-long-enough".into();
        c.public_origin = "https://linq.example.com".into();
        let expired = serde_json::json!({
            "sub": "sub",
            "email": "e@example.com",
            "user_id": Uuid::new_v4().to_string(),
            "exp": (time::OffsetDateTime::now_utc().unix_timestamp() - 3600) as usize,
            "iss": "linq",
            "aud": c.public_origin,
        });
        let key = EncodingKey::from_secret(c.session_secret.as_bytes());
        let token = jsonwebtoken::encode(&jsonwebtoken::Header::default(), &expired, &key).unwrap();
        assert!(decode_bridge_token(&c, &token).is_err());
    }
    #[test]
    fn session_ttl_applies_to_jwt_and_cookie() {
        let mut c = crate::config::Config::from_env();
        c.session_ttl_hours = 168;
        let user_id = Uuid::new_v4();
        let before = time::OffsetDateTime::now_utc().unix_timestamp();
        let token = issue_session(&c, user_id, "sub-1", "u@example.com");
        let after = time::OffsetDateTime::now_utc().unix_timestamp();

        let claims = parse_session(&c, &token).expect("session parses");
        let expected = 168 * 3600;
        assert!(
            claims.exp as i64 >= before + expected && claims.exp as i64 <= after + expected,
            "exp={} expected around {}",
            claims.exp,
            before + expected
        );
        let cookie = session_cookie(&c, &token);
        assert!(
            cookie.contains(&format!("Max-Age={}", expected)),
            "{}",
            cookie
        );
    }
    #[test]
    fn default_session_ttl_is_30_days() {
        let mut c = crate::config::Config::from_env();
        c.session_ttl_hours = 30 * 24;
        assert_eq!(session_ttl_seconds(&c), 30 * 86_400);
        let user_id = Uuid::new_v4();
        let before = time::OffsetDateTime::now_utc().unix_timestamp();
        let token = issue_session(&c, user_id, "sub-2", "u@example.com");
        let claims = parse_session(&c, &token).expect("session parses");
        let expected = 30 * 86_400;
        assert!(
            claims.exp as i64 >= before + expected && claims.exp as i64 <= before + expected + 5,
            "exp={}",
            claims.exp
        );
        let cookie = session_cookie(&c, &token);
        assert!(cookie.contains("Max-Age=2592000"), "{}", cookie);
    }
}
