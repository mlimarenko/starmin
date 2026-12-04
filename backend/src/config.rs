//! Settings: `config/default.toml` overlaid with `STARMIN__<SECTION>__<KEY>` environment
//! variables. Secrets are never passed by value, only as paths to files (`*_file`).

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use url::Url;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Settings {
    pub(crate) server: ServerSettings,
    pub(crate) database: DatabaseSettings,
    pub(crate) stalwart: StalwartSettings,
    pub(crate) auth: AuthSettings,
    pub(crate) user: UserConfig,
    #[serde(default)]
    pub(crate) rules: RulesSettings,
    #[serde(default)]
    pub(crate) error_reporting: ErrorReportingSettings,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ErrorReportingSettings {
    pub(crate) dsn_file: Option<PathBuf>,
    pub(crate) mesh_origin: Option<String>,
}

/// Shared date-window defaults; persisted Sieve offsets are never changed by configuration.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RulesSettings {
    pub(crate) default_utc_offset: String,
}

impl Default for RulesSettings {
    fn default() -> Self {
        Self {
            default_utc_offset: "+0300".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ServerSettings {
    pub(crate) admin: SurfaceSettings,
    pub(crate) user: SurfaceSettings,
    #[serde(default)]
    pub(crate) admin_base_path: AdminBasePath,
}

const SHARED_ORIGIN_ADMIN_PATH: &str = "/starmin";

#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct AdminBasePath(String);

impl Default for AdminBasePath {
    fn default() -> Self {
        Self("/".into())
    }
}

impl TryFrom<String> for AdminBasePath {
    type Error = &'static str;

    fn try_from(path: String) -> Result<Self, Self::Error> {
        if path == "/"
            || (path.len() <= 128
                && path.strip_prefix('/').is_some_and(|suffix| {
                    suffix.split('/').all(|segment| {
                        segment
                            .as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_alphanumeric)
                            && segment.bytes().all(|byte| {
                                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
                            })
                    })
                }))
        {
            Ok(Self(path))
        } else {
            Err("server.admin_base_path must be / or an absolute path without a trailing slash")
        }
    }
}

impl AdminBasePath {
    pub(crate) fn prefix(&self) -> &str {
        self.0.trim_end_matches('/')
    }

    pub(crate) fn path(&self, route: &str) -> String {
        format!("{}{route}", self.prefix())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SurfaceSettings {
    pub(crate) bind: SocketAddr,
    /// External URL of the panel: the SSO redirect URI derives from it; cookies require HTTPS.
    pub(crate) public_origin: Url,
    /// Directory with the built web UI, served as a single-page app. Empty or absent: not served.
    pub(crate) static_dir: Option<PathBuf>,
    /// Reverse proxies whose `X-Forwarded-For` is trusted (client IP in the audit log and rate limits).
    #[serde(default)]
    pub(crate) trusted_proxies: Vec<IpAddr>,
}

/// Connection metadata only. Never embed `StalwartSettings` in user state.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JmapSettings {
    pub(crate) base_url: Url,
    pub(crate) connect_to: Option<SocketAddr>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UserConfig {
    pub(crate) upstream: JmapSettings,
    pub(crate) auth: Option<crate::auth::user::UserAuthSettings>,
}

/// Runtime projection: no database password, service credentials or admin auth.
#[derive(Clone)]
pub(crate) struct UserSettings {
    pub(crate) server: SurfaceSettings,
    pub(crate) upstream: JmapSettings,
    pub(crate) auth: Option<crate::auth::user::UserAuthSettings>,
    pub(crate) rules: RulesSettings,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct DatabaseSettings {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) name: String,
    pub(crate) user: String,
    pub(crate) password_file: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct StalwartSettings {
    /// Stalwart base URL, e.g. `https://mail.example.com`; TLS is verified against this host name.
    pub(crate) base_url: Url,
    /// Connect to this address instead of resolving the host of `base_url` (split-horizon DNS,
    /// same-host deployments). Certificate verification still uses the host name.
    pub(crate) connect_to: Option<SocketAddr>,
    /// Service account of the panel in Stalwart (admin role with the `impersonate` permission).
    pub(crate) username: String,
    pub(crate) password_file: PathBuf,
    /// The instance's own Prometheus metrics source and the panel-owned history built from it.
    #[serde(default)]
    pub(crate) metrics: MetricsSettings,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct AuthSettings {
    pub(crate) session_ttl_seconds: i64,
    pub(crate) local_admin: Option<LocalAdminSettings>,
    pub(crate) oidc: Option<OidcSettings>,
}

/// Stalwart's community Prometheus endpoint and the panel-owned history built from it.
///
/// The section is optional: with no stanza the panel derives the endpoint from the parent
/// `stalwart.base_url`, keeps scraping (unauthenticated) and shows the source as unavailable
/// when Stalwart does not expose metrics. `username` and `password_file` are set together or
/// not at all; the password is never passed by value.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct MetricsSettings {
    /// Basic-auth user of the Stalwart metrics endpoint (`metrics.prometheus` auth).
    pub(crate) username: Option<String>,
    pub(crate) password_file: Option<PathBuf>,
    /// Explicit Prometheus endpoint, absolute http(s); defaults to
    /// `<stalwart.base_url>/metrics/prometheus`.
    pub(crate) url: Option<Url>,
    /// Sampling interval in seconds, from 5 through 86,400.
    #[serde(default = "default_scrape_interval_seconds")]
    pub(crate) scrape_interval_seconds: u64,
    /// How long the panel keeps its own samples, from 1 through 365 days.
    #[serde(default = "default_history_days")]
    pub(crate) history_days: u32,
}

impl Default for MetricsSettings {
    fn default() -> Self {
        Self {
            username: None,
            password_file: None,
            url: None,
            scrape_interval_seconds: default_scrape_interval_seconds(),
            history_days: default_history_days(),
        }
    }
}

impl MetricsSettings {
    /// The Prometheus endpoint to scrape, validating an explicit `url`.
    pub(crate) fn endpoint(&self, base_url: &Url) -> std::io::Result<Url> {
        let url = match &self.url {
            Some(url) => url.clone(),
            None => base_url
                .join("/metrics/prometheus")
                .map_err(std::io::Error::other)?,
        };
        if matches!(url.scheme(), "http" | "https") {
            Ok(url)
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "metrics.url must be an absolute http(s) URL",
            ))
        }
    }
}

fn default_scrape_interval_seconds() -> u64 {
    60
}

fn default_history_days() -> u32 {
    7
}

/// Local administrator: first sign-in and a fallback when SSO is unavailable.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct LocalAdminSettings {
    pub(crate) username: String,
    /// File with an argon2 PHC hash (`starmin hash-password`).
    pub(crate) password_hash_file: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OidcSettings {
    /// Sign-in button label, e.g. "Company SSO".
    pub(crate) display_name: String,
    pub(crate) issuer_url: Url,
    pub(crate) client_id: String,
    pub(crate) client_secret_file: PathBuf,
    /// Userinfo claim with the list of groups (Keycloak: "Group Membership" mapper).
    pub(crate) groups_claim: String,
    /// Exact group required for admission, never a source of application roles.
    pub(crate) allowed_group: String,
}

impl OidcSettings {
    pub(crate) fn validate(&self) -> std::io::Result<()> {
        if self.allowed_group.trim().is_empty()
            || !matches!(self.issuer_url.scheme(), "https" | "http")
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "auth.oidc requires a nonempty allowed_group and an http(s) issuer_url",
            ));
        }
        Ok(())
    }
}

impl Settings {
    pub(crate) fn load(config_dir: &Path) -> Result<Self, config::ConfigError> {
        Self::from_sources(Some(config_dir.join("default.toml")), std::env::vars())
    }

    /// Build settings from an optional TOML file and `STARMIN__*` variables.
    ///
    /// Split out from [`Self::load`] so tests can supply the variables without touching the
    /// process environment. Keys and list parsing are the canonical ones; nothing is special-cased
    /// per deployment.
    pub(crate) fn from_sources<I>(
        config_file: Option<PathBuf>,
        vars: I,
    ) -> Result<Self, config::ConfigError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let vars: std::collections::HashMap<_, _> = vars.into_iter().collect();
        let mut builder = config::Config::builder();
        if let Some(path) = config_file {
            builder = builder.add_source(config::File::from(path).required(false));
        }
        let settings: Self = builder
            .add_source(
                config::Environment::with_prefix("STARMIN")
                    .prefix_separator("__")
                    .separator("__")
                    .try_parsing(true)
                    // List values from the environment are comma-separated.
                    .list_separator(",")
                    .with_list_parse_key("server.admin.trusted_proxies")
                    .with_list_parse_key("server.user.trusted_proxies")
                    .source(Some(vars.clone())),
            )
            // Offsets are strings: numeric environment parsing would turn +0300 into 300.
            .set_override_option(
                "rules.default_utc_offset",
                vars.get("STARMIN__RULES__DEFAULT_UTC_OFFSET").cloned(),
            )?
            .build()?
            .try_deserialize()?;
        crate::sieve::validate_offset(&settings.rules.default_utc_offset).map_err(|_| {
            config::ConfigError::Message("rules.default_utc_offset must be +HHMM or -HHMM".into())
        })?;
        let metrics = &settings.stalwart.metrics;
        for surface in [&settings.server.admin, &settings.server.user] {
            validate_origin(&surface.public_origin)
                .map_err(|error| config::ConfigError::Message(error.to_string()))?;
        }
        if settings.server.admin.bind == settings.server.user.bind {
            return Err(config::ConfigError::Message(
                "admin and user binds must differ".into(),
            ));
        }
        if settings.server.admin.public_origin.origin()
            == settings.server.user.public_origin.origin()
            && settings.server.admin_base_path.prefix() != SHARED_ORIGIN_ADMIN_PATH
        {
            return Err(config::ConfigError::Message(format!(
                "a shared origin requires server.admin_base_path = {SHARED_ORIGIN_ADMIN_PATH}"
            )));
        }
        if settings
            .server
            .admin
            .static_dir
            .as_ref()
            .is_some_and(|dir| !dir.as_os_str().is_empty())
            && settings.server.admin.static_dir == settings.server.user.static_dir
        {
            return Err(config::ConfigError::Message(
                "admin and user static roots must differ".into(),
            ));
        }
        if let Some(oidc) = &settings.auth.oidc {
            oidc.validate()
                .map_err(|error| config::ConfigError::Message(error.to_string()))?;
        }
        if !(5..=86_400).contains(&metrics.scrape_interval_seconds) {
            return Err(config::ConfigError::Message(
                "stalwart.metrics.scrape_interval_seconds must be between 5 and 86400".into(),
            ));
        }
        if !(1..=365).contains(&metrics.history_days) {
            return Err(config::ConfigError::Message(
                "stalwart.metrics.history_days must be between 1 and 365".into(),
            ));
        }
        Ok(settings)
    }
}

fn validate_origin(origin: &Url) -> std::io::Result<()> {
    let localhost = matches!(origin.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if (origin.scheme() != "https" && !(origin.scheme() == "http" && localhost))
        || !origin.username().is_empty()
        || origin.password().is_some()
        || origin.query().is_some()
        || origin.fragment().is_some()
        || origin.path() != "/"
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "public_origin must be an HTTPS origin, or HTTP localhost for development",
        ));
    }
    Ok(())
}

/// Canonical unprivileged test configuration derived from the committed defaults.
#[cfg(test)]
pub(crate) fn test_settings() -> Settings {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/default.toml");
    let mut settings = Settings::from_sources(Some(path), std::iter::empty()).unwrap();
    settings.server.admin.static_dir = None;
    settings.server.user.static_dir = None;
    settings.auth.local_admin = None;
    settings.stalwart.password_file = "/dev/null".into();
    settings.database.password_file = "/dev/null".into();
    settings
}

/// Read a secret from a file, without the trailing newline.
pub(crate) fn read_secret(path: &Path) -> std::io::Result<String> {
    Ok(std::fs::read_to_string(path)?
        .trim_end_matches(['\r', '\n'])
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The committed default file: the panel must start with no environment overrides.
    fn defaults() -> Settings {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/default.toml");
        Settings::from_sources(Some(path), std::iter::empty()).unwrap()
    }

    /// The committed default file overlaid with `STARMIN__*` variables, as at run time.
    fn from_env<I: IntoIterator<Item = (String, String)>>(vars: I) -> Settings {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/default.toml");
        Settings::from_sources(Some(path), vars).unwrap()
    }

    fn env(key: &str, value: &str) -> (String, String) {
        (key.to_owned(), value.to_owned())
    }

    #[test]
    fn default_file_parses_and_metrics_is_optional() {
        let s = defaults();
        assert!(s.auth.oidc.is_none());
        assert_eq!(s.stalwart.metrics.scrape_interval_seconds, 60);
        assert_eq!(s.stalwart.metrics.history_days, 7);
        // Absent credentials: the source is scraped unauthenticated and reported unavailable.
        assert!(s.stalwart.metrics.username.is_none());
        assert!(s.stalwart.metrics.password_file.is_none());
    }

    #[test]
    fn admin_mount_parses_from_the_environment_without_changing_user_urls() {
        let key = "STARMIN__SERVER__ADMIN_BASE_PATH";
        assert_eq!(defaults().server.admin_base_path.path("/login"), "/login");
        let settings = from_env([env(key, "/tools/admin")]);
        assert_eq!(
            settings.server.admin_base_path.path("/login"),
            "/tools/admin/login"
        );
        assert_eq!(settings.server.user.public_origin.path(), "/");
        let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/default.toml");
        for invalid in [
            "admin",
            "/admin/",
            "//example.org",
            "/../admin",
            "/admin%2fother",
            "/admin?x=y",
            "/{*any}",
        ] {
            assert!(
                Settings::from_sources(Some(config.clone()), [env(key, invalid)]).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn shared_origin_reserves_distinct_paths_for_admin_and_personal_routes() {
        let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/default.toml");
        for (prefix, allowed) in [
            ("/starmin", true),
            ("/", false),
            ("/api", false),
            ("/mail", false),
            ("/auth", false),
        ] {
            let result = Settings::from_sources(
                Some(config.clone()),
                [
                    env(
                        "STARMIN__SERVER__ADMIN__PUBLIC_ORIGIN",
                        "https://mail.example.com",
                    ),
                    env(
                        "STARMIN__SERVER__USER__PUBLIC_ORIGIN",
                        "https://mail.example.com",
                    ),
                    env("STARMIN__SERVER__ADMIN_BASE_PATH", prefix),
                ],
            );
            assert_eq!(result.is_ok(), allowed, "{prefix}");
        }
    }

    #[test]
    fn rule_offset_defaults_and_environment_preserve_signed_zero_padded_strings() {
        assert_eq!(defaults().rules.default_utc_offset, "+0300");
        for offset in ["+0300", "+0000", "-0530", "+2359"] {
            let s = from_env([env("STARMIN__RULES__DEFAULT_UTC_OFFSET", offset)]);
            assert_eq!(s.rules.default_utc_offset, offset);
        }
    }

    #[test]
    fn invalid_rule_offset_prevents_startup() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/default.toml");
        for offset in ["", "300", "+03:00", "+2400", "-0060", " +0300", "GMT+3"] {
            assert!(
                Settings::from_sources(
                    Some(path.clone()),
                    [env("STARMIN__RULES__DEFAULT_UTC_OFFSET", offset)],
                )
                .is_err(),
                "{offset:?}"
            );
        }
    }

    #[test]
    fn single_listener_overrides_are_rejected_instead_of_ignored() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/default.toml");
        for (key, value) in [
            ("BIND", "127.0.0.1:9090"),
            ("PUBLIC_ORIGIN", "https://admin.example.com"),
            ("STATIC_DIR", "/app/web"),
            ("TRUSTED_PROXIES", "127.0.0.1"),
        ] {
            assert!(
                Settings::from_sources(
                    Some(path.clone()),
                    [env(&format!("STARMIN__SERVER__{key}"), value)]
                )
                .is_err()
            );
        }
    }

    #[test]
    fn admission_group_parses_from_environment() {
        let s = from_env([
            env("STARMIN__AUTH__OIDC__DISPLAY_NAME", "Company SSO"),
            env(
                "STARMIN__AUTH__OIDC__ISSUER_URL",
                "https://sso.example.com/realms/example",
            ),
            env("STARMIN__AUTH__OIDC__CLIENT_ID", "starmin"),
            env(
                "STARMIN__AUTH__OIDC__CLIENT_SECRET_FILE",
                "/run/secrets/oidc",
            ),
            env("STARMIN__AUTH__OIDC__GROUPS_CLAIM", "groups"),
            env("STARMIN__AUTH__OIDC__ALLOWED_GROUP", "/starmin"),
        ]);
        assert_eq!(s.auth.oidc.unwrap().allowed_group, "/starmin");
    }

    #[test]
    fn metrics_credentials_parse_from_nested_stalwart_section() {
        let s = from_env([
            env("STARMIN__STALWART__METRICS__USERNAME", "prometheus"),
            env(
                "STARMIN__STALWART__METRICS__PASSWORD_FILE",
                "/run/secrets/metrics",
            ),
        ]);
        assert_eq!(s.stalwart.metrics.username.as_deref(), Some("prometheus"));
        assert_eq!(
            s.stalwart.metrics.password_file.as_deref(),
            Some(Path::new("/run/secrets/metrics"))
        );
        // The endpoint derives from the Stalwart base URL.
        assert_eq!(
            s.stalwart
                .metrics
                .endpoint(&s.stalwart.base_url)
                .unwrap()
                .as_str(),
            "https://mail.example.com/metrics/prometheus"
        );
    }

    /// Old role mapping is rejected, not silently accepted or used as a fallback.
    #[test]
    fn legacy_role_mapping_is_rejected() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/default.toml");
        let error = Settings::from_sources(
            Some(path),
            [
                env("STARMIN__AUTH__OIDC__DISPLAY_NAME", "Company SSO"),
                env(
                    "STARMIN__AUTH__OIDC__ISSUER_URL",
                    "https://sso.example.com/realms/example",
                ),
                env("STARMIN__AUTH__OIDC__CLIENT_ID", "starmin"),
                env(
                    "STARMIN__AUTH__OIDC__CLIENT_SECRET_FILE",
                    "/run/secrets/oidc",
                ),
                env("STARMIN__AUTH__OIDC__GROUPS_CLAIM", "groups"),
                env("STARMIN__AUTH__OIDC__ALLOWED_GROUP", "/starmin"),
                env("STARMIN__AUTH__OIDC__ROLE_GROUPS__ADMIN", "/admins"),
            ],
        )
        .expect_err("old role mapping must be rejected");
        assert!(error.to_string().contains("unknown field"));
    }

    /// Secrets are files, never inline: an inline password key is not a recognised setting.
    #[test]
    fn metrics_password_is_only_a_file_path() {
        let s = from_env([env("STARMIN__STALWART__METRICS__PASSWORD", "inline-secret")]);
        assert!(s.stalwart.metrics.password_file.is_none());
        assert!(s.stalwart.metrics.username.is_none());
    }

    #[test]
    fn session_ttl_override_from_environment() {
        let s = from_env([env("STARMIN__AUTH__SESSION_TTL_SECONDS", "1800")]);
        assert_eq!(s.auth.session_ttl_seconds, 1800);
    }

    #[test]
    fn metrics_sampling_and_retention_are_bounded_at_configuration_load() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/default.toml");
        for (key, value) in [
            ("SCRAPE_INTERVAL_SECONDS", "0"),
            ("SCRAPE_INTERVAL_SECONDS", "3000000000"),
            ("SCRAPE_INTERVAL_SECONDS", "18446744073709551615"),
            ("HISTORY_DAYS", "0"),
            ("HISTORY_DAYS", "4294967295"),
        ] {
            assert!(
                Settings::from_sources(
                    Some(path.clone()),
                    [env(&format!("STARMIN__STALWART__METRICS__{key}"), value)],
                )
                .is_err(),
                "out-of-range metrics setting must be rejected: {key}"
            );
        }
        for interval in ["5", "86400"] {
            assert_eq!(
                from_env([env(
                    "STARMIN__STALWART__METRICS__SCRAPE_INTERVAL_SECONDS",
                    interval
                )])
                .stalwart
                .metrics
                .scrape_interval_seconds
                .to_string(),
                interval,
            );
        }
    }
}
