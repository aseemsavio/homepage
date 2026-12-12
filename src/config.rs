use std::env;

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
    pub session_secret: String,
    pub public_origin: String,
    pub admin_emails: Vec<String>,
    pub disable_auth: bool,
    pub cookie_secure: bool,
}

fn env_or(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_string())
}

impl Config {
    pub fn from_env() -> Self {
        let oidc_issuer = env::var("OIDC_ISSUER").ok().filter(|s| !s.trim().is_empty());
        let oidc_issuer_internal = env::var("OIDC_ISSUER_INTERNAL").ok().filter(|s| !s.trim().is_empty());
        let oidc_client_id = env::var("OIDC_CLIENT_ID").ok().filter(|s| !s.trim().is_empty());
        let oidc_client_secret = env::var("OIDC_CLIENT_SECRET").ok().filter(|s| !s.trim().is_empty());
        let oidc_redirect_uri = env::var("OIDC_REDIRECT_URI").ok().filter(|s| !s.trim().is_empty());
        let public_origin = env_or("PUBLIC_ORIGIN", "http://localhost:3000").trim_end_matches('/').to_string();
        let session_secret = env_or("SESSION_SECRET", &env_or("OIDC_CLIENT_SECRET", "homepage-dev-session-secret-change-me"));
        let admin_emails = env_or("ADMIN_EMAILS", "")
            .split(',')
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        Self {
            bind_addr: env_or("BIND_ADDR", "0.0.0.0:3000"),
            database_url: env_or("DATABASE_URL", "postgres://homepage:homepage@localhost:5432/homepage"),
            oidc_issuer,
            oidc_issuer_internal,
            oidc_client_id,
            oidc_client_secret,
            oidc_redirect_uri,
            oidc_scopes: env_or("OIDC_SCOPES", "openid profile email offline_access"),
            session_secret,
            public_origin,
            admin_emails,
            disable_auth: env_or("DISABLE_AUTH", "false").to_lowercase() == "true" || env_or("DISABLE_AUTH", "false") == "1",
            cookie_secure: env_or("COOKIE_SECURE", "false").to_lowercase() == "true",
        }
    }
    pub fn oidc_enabled(&self) -> bool {
        !self.disable_auth && self.oidc_issuer.is_some() && self.oidc_client_id.is_some()
    }
    pub fn server_issuer(&self) -> Option<String> {
        self.oidc_issuer_internal.clone().or_else(|| self.oidc_issuer.clone())
    }
    /// Authority (host:port) that Zitadel's instance was first discovered with (external issuer).
    /// Server-side requests to the internal URL must send this as the HTTP Host header,
    /// otherwise Zitadel (bound to ExternalDomain `localhost`) returns "instance not found".
    pub fn host_override(&self) -> Option<String> {
        if self.oidc_issuer_internal.is_none() { return None; }
        let ext = self.oidc_issuer.clone()?;
        if let Ok(u) = url::Url::parse(&ext) { u.host_str().map(|h| if let Some(p) = u.port() { format!("{}:{}", h, p) } else { h.to_string() }) } else { None }
    }
    /// Rewrite an external issuer URL (e.g. jwks_uri from discovery) to the internal server URL.
    pub fn rewrite_to_server(&self, external_url: &str) -> String {
        if let (Some(internal), Some(ext)) = (&self.oidc_issuer_internal, &self.oidc_issuer) {
            if external_url.starts_with(ext.trim_end_matches('/')) {
                return external_url.replacen(ext.trim_end_matches('/'), internal.trim_end_matches('/'), 1);
            }
        }
        external_url.to_string()
    }
    pub fn effective_redirect_uri(&self) -> String {
        self.oidc_redirect_uri.clone().unwrap_or_else(|| format!("{}/auth/callback", self.public_origin))
    }
}
