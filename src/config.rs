use std::env;

pub const PLACEHOLDER_SESSION_SECRETS: &[&str] = &[
    "",
    "change-me",
    "change-me-to-a-long-random-string",
    "linq-dev-session-secret-change-me",
    "homepage-dev-session-secret-change-me",
    "test-secret-123456",
    "dev-secret",
    "secret",
];

#[derive(Debug, Clone)]
pub struct Config {
    pub bind_addr: String,
    pub database_url: String,
    pub oidc_issuer: Option<String>,
    pub oidc_issuer_internal: Option<String>,
    pub oidc_client_id: Option<String>,
    pub oidc_client_secret: Option<String>,
    pub oidc_redirect_uri: Option<String>,
    pub oidc_scopes: String,
    pub oidc_extra_audiences: Vec<String>,
    pub oidc_admin_roles: Vec<String>,
    pub oidc_allow_unverified_email: bool,
    pub oauth_allowed_redirect_origins: Vec<String>,
    pub session_secret: String,
    /// Browser session lifetime in hours. Applied to both JWT `exp` and cookie Max-Age.
    pub session_ttl_hours: u64,
    pub public_origin: String,
    pub admin_emails: Vec<String>,
    pub disable_auth: bool,
    pub cookie_secure: bool,
    pub log_format: String,
    pub metrics_token: Option<String>,
    pub app_env: String,
    pub otel_enabled: bool,
    /// Allow OpenGraph previews to reach loopback/RFC1918/link-local targets so
    /// LAN links can have thumbnails. Off by default: this is SSRF surface.
    pub preview_allow_private: bool,
    /// Admin impersonation is opt-in and off by default.
    pub impersonation_enabled: bool,
    /// Import upload size cap in bytes. Larger than the 1 MiB JSON limit.
    pub import_max_file_bytes: usize,
    /// Maximum bookmark rows accepted in one import file.
    pub import_max_items: usize,
    /// Maximum import uploads per user per rolling hour.
    pub import_rate_limit_per_hour: i64,
    /// Artificial pause between background metadata fetches, in milliseconds.
    pub metadata_fetch_interval_ms: u64,
}

fn env_or(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_string())
}
fn env_nonempty(key: &str) -> Option<String> {
    env::var(key).ok().filter(|s| !s.trim().is_empty())
}
fn parse_bool(key: &str, default: bool) -> bool {
    match env::var(key) {
        Ok(v) => matches!(v.trim().to_lowercase().as_str(), "true" | "1" | "yes"),
        Err(_) => default,
    }
}
fn env_parse<T: std::str::FromStr>(key: &str, default: T) -> T {
    env_nonempty(key)
        .and_then(|v| v.trim().parse::<T>().ok())
        .unwrap_or(default)
}
fn parse_session_ttl_hours(raw: Option<&str>) -> Result<u64, String> {
    const DEFAULT_HOURS: u64 = 30 * 24;
    let Some(raw) = raw else {
        return Ok(DEFAULT_HOURS);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(DEFAULT_HOURS);
    }
    let hours: u64 = trimmed.parse().map_err(|_| {
        format!("SESSION_TTL_HOURS must be a positive integer number of hours, got '{trimmed}'")
    })?;
    if hours == 0 {
        return Err("SESSION_TTL_HOURS must be greater than 0".to_string());
    }
    if hours > (i64::MAX as u64 / 3600) {
        return Err(format!("SESSION_TTL_HOURS is too large: {hours}"));
    }
    Ok(hours)
}
fn split_csv(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}
impl Config {
    pub fn from_env() -> Self {
        let public_origin = env_or("PUBLIC_ORIGIN", "http://localhost:3000")
            .trim_end_matches('/')
            .to_string();
        let is_https = public_origin.starts_with("https://");
        let cookie_secure = parse_bool("COOKIE_SECURE", is_https);
        let session_secret = env_nonempty("SESSION_SECRET")
            .unwrap_or_else(|| env_or("OIDC_CLIENT_SECRET", "linq-dev-session-secret-change-me"));
        // Invalid values become 0 so validate_startup reports a clear error instead of
        // silently falling back to the default lifetime.
        let session_ttl_raw = env::var("SESSION_TTL_HOURS").ok();
        let session_ttl_hours = parse_session_ttl_hours(session_ttl_raw.as_deref()).unwrap_or(0);
        let admin_roles_raw = env_or("OIDC_ADMIN_ROLES", "admin");
        let admin_roles: Vec<String> = split_csv(&admin_roles_raw);
        Self {
            bind_addr: env_or("BIND_ADDR", "0.0.0.0:3000"),
            database_url: env_or("DATABASE_URL", "postgres://linq:linq@localhost:5432/linq"),
            oidc_issuer: env_nonempty("OIDC_ISSUER"),
            oidc_issuer_internal: env_nonempty("OIDC_ISSUER_INTERNAL"),
            oidc_client_id: env_nonempty("OIDC_CLIENT_ID"),
            oidc_client_secret: env_nonempty("OIDC_CLIENT_SECRET"),
            oidc_redirect_uri: env_nonempty("OIDC_REDIRECT_URI"),
            oidc_scopes: env_or("OIDC_SCOPES", "openid profile email offline_access"),
            oidc_extra_audiences: split_csv(&env_or("OIDC_EXTRA_AUDIENCES", "")),
            oidc_admin_roles: if admin_roles.is_empty() {
                vec!["admin".to_string()]
            } else {
                admin_roles
            },
            oidc_allow_unverified_email: parse_bool("OIDC_ALLOW_UNVERIFIED_EMAIL", false),
            oauth_allowed_redirect_origins: split_csv(&env_or(
                "OAUTH_ALLOWED_REDIRECT_ORIGINS",
                "",
            ))
            .iter()
            .map(|s| s.trim_end_matches('/').to_string())
            .collect(),
            session_secret,
            session_ttl_hours,
            public_origin,
            admin_emails: split_csv(&env_or("ADMIN_EMAILS", ""))
                .iter()
                .map(|s| s.to_lowercase())
                .collect(),
            disable_auth: parse_bool("DISABLE_AUTH", false),
            cookie_secure,
            log_format: env_or("LOG_FORMAT", "json").to_lowercase(),
            metrics_token: env_nonempty("METRICS_TOKEN"),
            app_env: env_or("APP_ENV", &env_or("ENVIRONMENT", "development")).to_lowercase(),
            // OTEL export is enabled only when an endpoint is configured (env read in observability too).
            otel_enabled: env::var("OTEL_EXPORTER_OTLP_ENDPOINT")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false),
            preview_allow_private: parse_bool("PREVIEW_ALLOW_PRIVATE", false),
            impersonation_enabled: parse_bool("IMPERSONATION_ENABLED", false),
            import_max_file_bytes: env_parse("IMPORT_MAX_FILE_BYTES", 25 * 1024 * 1024)
                .clamp(1024 * 1024, 100 * 1024 * 1024) as usize,
            import_max_items: env_parse("IMPORT_MAX_ITEMS", 20_000).clamp(1, 100_000) as usize,
            import_rate_limit_per_hour: env_parse("IMPORT_RATE_LIMIT_PER_HOUR", 20).clamp(1, 1000),
            metadata_fetch_interval_ms: env_parse("METADATA_FETCH_INTERVAL_MS", 250).min(60_000)
                as u64,
        }
    }
    pub fn is_production(&self) -> bool {
        self.app_env == "production" || self.public_origin.starts_with("https://")
    }
    /// Startup guards. Local development (http + DISABLE_AUTH or localhost) keeps a bypass.
    pub fn validate_startup(&self) -> Result<(), String> {
        if self.session_ttl_hours == 0 {
            return Err(
                "SESSION_TTL_HOURS must be a positive integer number of hours (e.g. 720).".into(),
            );
        }
        if self.session_ttl_hours > (i64::MAX as u64 / 3600) {
            return Err(format!(
                "SESSION_TTL_HOURS is too large: {}",
                self.session_ttl_hours
            ));
        }
        if self.disable_auth {
            return Ok(());
        }
        if self.is_production() {
            if PLACEHOLDER_SESSION_SECRETS.contains(&self.session_secret.as_str())
                || self.session_secret.len() < 16
            {
                return Err("SESSION_SECRET is missing, too short, or the default placeholder. Set a long random SESSION_SECRET (>=16 chars) in production.".into());
            }
            if self.public_origin.starts_with("https://") && !self.cookie_secure {
                return Err("PUBLIC_ORIGIN is HTTPS but COOKIE_SECURE=false. Set COOKIE_SECURE=true (or remove it to default to true for HTTPS).".into());
            }
        }
        // Even outside explicit production, a placeholder with a public (non-localhost) HTTPS origin never passes above.
        Ok(())
    }
    pub fn oidc_enabled(&self) -> bool {
        !self.disable_auth && self.oidc_issuer.is_some() && self.oidc_client_id.is_some()
    }
    pub fn allowed_audiences(&self) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(id) = &self.oidc_client_id {
            if !id.is_empty() {
                v.push(id.clone());
            }
        }
        for a in &self.oidc_extra_audiences {
            if !v.contains(a) {
                v.push(a.clone());
            }
        }
        v
    }
    pub fn is_admin_email(&self, email: &str) -> bool {
        self.admin_emails
            .iter()
            .any(|e| e.eq_ignore_ascii_case(email.trim()))
    }
    pub fn server_issuer(&self) -> Option<String> {
        self.oidc_issuer_internal
            .clone()
            .or_else(|| self.oidc_issuer.clone())
    }
    pub fn host_override(&self) -> Option<String> {
        self.oidc_issuer_internal.as_ref()?;
        let ext = self.oidc_issuer.clone()?;
        if let Ok(u) = url::Url::parse(&ext) {
            u.host_str().map(|h| {
                if let Some(p) = u.port() {
                    format!("{}:{}", h, p)
                } else {
                    h.to_string()
                }
            })
        } else {
            None
        }
    }
    pub fn rewrite_to_server(&self, external_url: &str) -> String {
        if let (Some(internal), Some(ext)) = (&self.oidc_issuer_internal, &self.oidc_issuer) {
            if external_url.starts_with(ext.trim_end_matches('/')) {
                return external_url.replacen(
                    ext.trim_end_matches('/'),
                    internal.trim_end_matches('/'),
                    1,
                );
            }
        }
        external_url.to_string()
    }
    pub fn effective_redirect_uri(&self) -> String {
        self.oidc_redirect_uri
            .clone()
            .unwrap_or_else(|| format!("{}/auth/callback", self.public_origin))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cfg_with(secret: &str, origin: &str, secure: bool, disable: bool) -> Config {
        Config {
            bind_addr: "127.0.0.1:3000".into(),
            database_url: "postgres://x".into(),
            oidc_issuer: None,
            oidc_issuer_internal: None,
            oidc_client_id: Some("cid".into()),
            oidc_client_secret: None,
            oidc_redirect_uri: None,
            oidc_scopes: "openid".into(),
            oidc_extra_audiences: vec!["api".into()],
            oidc_admin_roles: vec!["admin".into()],
            oidc_allow_unverified_email: false,
            oauth_allowed_redirect_origins: vec![],
            session_secret: secret.into(),
            session_ttl_hours: 30 * 24,
            public_origin: origin.into(),
            admin_emails: vec![],
            disable_auth: disable,
            cookie_secure: secure,
            log_format: "json".into(),
            metrics_token: None,
            app_env: "development".into(),
            otel_enabled: false,
            preview_allow_private: false,
            impersonation_enabled: false,
            import_max_file_bytes: 25 * 1024 * 1024,
            import_max_items: 20_000,
            import_rate_limit_per_hour: 10,
            metadata_fetch_interval_ms: 0,
        }
    }
    #[test]
    fn prod_rejects_placeholder_secret() {
        assert!(cfg_with(
            "change-me-to-a-long-random-string",
            "https://example.com",
            true,
            false
        )
        .validate_startup()
        .is_err());
        assert!(cfg_with(
            "a-very-long-random-production-secret",
            "https://example.com",
            true,
            false
        )
        .validate_startup()
        .is_ok());
        assert!(cfg_with(
            "linq-dev-session-secret-change-me",
            "http://localhost:3000",
            false,
            true
        )
        .validate_startup()
        .is_ok());
    }
    #[test]
    fn prod_rejects_insecure_cookie_on_https() {
        assert!(cfg_with(
            "a-very-long-random-production-secret",
            "https://example.com",
            false,
            false
        )
        .validate_startup()
        .is_err());
    }
    #[test]
    fn audiences_include_client_and_extras() {
        let c = cfg_with("x", "http://localhost:3000", false, false);
        assert_eq!(
            c.allowed_audiences(),
            vec!["cid".to_string(), "api".to_string()]
        );
    }
    #[test]
    fn session_ttl_defaults_to_30_days() {
        assert_eq!(parse_session_ttl_hours(None).unwrap(), 30 * 24);
        assert_eq!(parse_session_ttl_hours(Some("")).unwrap(), 30 * 24);
        assert_eq!(parse_session_ttl_hours(Some("  ")).unwrap(), 30 * 24);
    }
    #[test]
    fn session_ttl_accepts_custom_hours() {
        assert_eq!(parse_session_ttl_hours(Some("168")).unwrap(), 168);
        assert_eq!(parse_session_ttl_hours(Some(" 1 ")).unwrap(), 1);
    }
    #[test]
    fn session_ttl_rejects_invalid_and_zero() {
        for bad in ["0", "-1", "abc", "1.5", "24h", "99999999999999999999999"] {
            assert!(
                parse_session_ttl_hours(Some(bad)).is_err(),
                "expected invalid TTL: {bad}"
            );
        }
        let mut c = cfg_with("x", "http://localhost:3000", false, true);
        c.session_ttl_hours = 0;
        let err = c.validate_startup().unwrap_err();
        assert!(err.contains("SESSION_TTL_HOURS"), "{}", err);
    }
    #[test]
    fn session_ttl_from_env_and_rejects_bad_values() {
        use std::sync::Mutex;
        static ENV_LOCK: Mutex<()> = Mutex::new(());
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let previous = env::var("SESSION_TTL_HOURS").ok();

        env::remove_var("SESSION_TTL_HOURS");
        let c = Config::from_env();
        assert_eq!(c.session_ttl_hours, 30 * 24);
        assert!(c.validate_startup().is_ok());

        env::set_var("SESSION_TTL_HOURS", "168");
        let c = Config::from_env();
        assert_eq!(c.session_ttl_hours, 168);
        assert!(c.validate_startup().is_ok());

        for bad in ["0", "-4", "nope"] {
            env::set_var("SESSION_TTL_HOURS", bad);
            let c = Config::from_env();
            let err = c.validate_startup().unwrap_err();
            assert!(err.contains("SESSION_TTL_HOURS"), "{}", err);
        }

        match previous {
            Some(v) => env::set_var("SESSION_TTL_HOURS", v),
            None => env::remove_var("SESSION_TTL_HOURS"),
        }
    }
}
