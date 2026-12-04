//! Single sign-on (OpenID Connect, authorization code + PKCE).
//!
//! Identity and groups come from the userinfo endpoint, called server-side with the access
//! token obtained by exchanging the code as a confidential client. The exact configured
//! `auth.oidc.allowed_group` admits sign-in; application roles never come from the IdP.
//!
//! The callback also proves it comes from the browser that started the sign-in. `state` alone
//! does not: anyone allowed to sign in can start their own flow and learn a `state`, then make
//! a victim browse `/api/v1/auth/sso/callback?code=…&state=…`; the server would trade the
//! attacker's code (whose PKCE verifier the attacker knows) and open the victim's session as
//! the attacker. There is no ID token in this flow, so a `nonce` would not help; the honest
//! fix is a binding secret that only the initiating browser holds (see [`Sso::start`]).

use std::time::Duration;

use base64::Engine as _;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use url::Url;

use super::random_token;
use crate::config::{AdminBasePath, OidcSettings, read_secret};
use crate::error::{AppError, AppResult};

const LOGIN_TTL_MINUTES: i32 = 10;

pub(crate) struct Sso {
    cfg: OidcSettings,
    client_secret: String,
    redirect_uri: Url,
    base_path: AdminBasePath,
    http: reqwest::Client,
    endpoints: tokio::sync::OnceCell<Endpoints>,
}

#[derive(Debug, Deserialize)]
struct Endpoints {
    #[serde(rename = "authorization_endpoint")]
    authorization: Url,
    #[serde(rename = "token_endpoint")]
    token: Url,
    #[serde(rename = "userinfo_endpoint")]
    userinfo: Url,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
}

/// Who signed in through SSO.
#[derive(Debug)]
pub(crate) struct Identity {
    pub(crate) issuer: String,
    pub(crate) subject: String,
    pub(crate) login: String,
    pub(crate) name: String,
}

/// A freshly started sign-in: the IdP URL to send the browser to, and the opaque binding secret
/// the caller must pin to that browser's cookie jar. The binding is secret; never log it.
pub(crate) struct Started {
    pub(crate) authorize_url: Url,
    pub(crate) state: String,
    pub(crate) binding: String,
}

/// SHA-256 of a binding secret, as stored in `sso_logins.binding_hash`.
pub(crate) fn binding_hash(binding: &str) -> Vec<u8> {
    Sha256::digest(binding.as_bytes()).to_vec()
}

/// Compare two byte slices without leaking where the first difference is. The length is not a
/// secret (both sides are SHA-256 digests), so an early length check is fine.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut difference = 0u8;
    for (x, y) in a.iter().zip(b) {
        difference |= x ^ y;
    }
    difference == 0
}

impl Sso {
    pub(crate) fn new(
        cfg: &OidcSettings,
        public_origin: &Url,
        base_path: &AdminBasePath,
    ) -> std::io::Result<Self> {
        cfg.validate()?;
        Ok(Self {
            client_secret: read_secret(&cfg.client_secret_file)?,
            redirect_uri: public_origin
                .join(&base_path.path("/api/v1/auth/sso/callback"))
                .map_err(std::io::Error::other)?,
            base_path: base_path.clone(),
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(15))
                .build()
                .map_err(std::io::Error::other)?,
            cfg: cfg.clone(),
            endpoints: tokio::sync::OnceCell::new(),
        })
    }

    pub(crate) fn display_name(&self) -> &str {
        &self.cfg.display_name
    }

    async fn endpoints(&self) -> AppResult<&Endpoints> {
        self.endpoints
            .get_or_try_init(|| async {
                let url = format!(
                    "{}/.well-known/openid-configuration",
                    self.cfg.issuer_url.as_str().trim_end_matches('/')
                );
                self.http
                    .get(url)
                    .send()
                    .await
                    .and_then(reqwest::Response::error_for_status)
                    .map_err(AppError::upstream)?
                    .json::<Endpoints>()
                    .await
                    .map_err(AppError::upstream)
            })
            .await
    }

    /// Start a sign-in: store state and PKCE verifier, return the IdP authorization URL.
    ///
    /// Also mints an opaque *binding* secret, returned separately so the caller can pin it to
    /// the browser's cookie jar; only its SHA-256 is stored. The binding is not part of the
    /// authorization URL and never reaches the IdP — it exists so that a later callback can be
    /// matched to the browser that started this flow (see [`Self::finish`]).
    pub(crate) async fn start(&self, db: &PgPool, return_to: &str) -> AppResult<Started> {
        let endpoints = self.endpoints().await?;
        let state = random_token();
        let verifier = random_token();
        let binding = random_token();
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(verifier.as_bytes()));
        sqlx::query("DELETE FROM sso_logins WHERE created_at < now() - make_interval(mins => $1)")
            .bind(LOGIN_TTL_MINUTES)
            .execute(db)
            .await?;
        sqlx::query(
            "INSERT INTO sso_logins (state, pkce_verifier, return_to, binding_hash) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(&state)
        .bind(&verifier)
        .bind(safe_return_to(
            return_to,
            &self.redirect_uri,
            &self.base_path,
        ))
        .bind(binding_hash(&binding))
        .execute(db)
        .await?;
        let mut url = endpoints.authorization.clone();
        url.query_pairs_mut()
            .append_pair("client_id", &self.cfg.client_id)
            .append_pair("response_type", "code")
            .append_pair("scope", "openid profile email")
            .append_pair("redirect_uri", self.redirect_uri.as_str())
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        Ok(Started {
            authorize_url: url,
            state,
            binding,
        })
    }

    /// Finish a sign-in by code; return the identity and where to send the user.
    ///
    /// The pending row is looked up by `state` and completed **only** when `binding` hashes to
    /// the stored `binding_hash`; the hash comparison is constant time. The row is consumed by
    /// the one-shot `DELETE … RETURNING` at the moment of the match, never before:
    ///
    /// * no row for `state` (never started, already consumed, or expired — expired rows are
    ///   deleted on the next [`Self::start`]) → declined, and the IdP is never called;
    /// * row present but cookie absent or hashes differently → declined **without** deleting
    ///   the row, so a forged callback cannot cancel a legitimate sign-in that is still in
    ///   flight and does not disturb other browsers;
    /// * row present and hash matches → the row is deleted and the code is traded exactly once.
    ///
    /// Concurrency limit: the row is a single one-shot record, so a second callback for the
    /// same `state` — a browser retry, or a genuine race — finds nothing and fails, even with a
    /// correct binding, and its code is left untraded. The first callback to match wins.
    pub(crate) async fn finish(
        &self,
        db: &PgPool,
        code: &str,
        state: &str,
        binding: Option<&str>,
    ) -> AppResult<(Identity, String)> {
        let pending: Option<(Vec<u8>, String, String)> = sqlx::query_as(
            "SELECT binding_hash, pkce_verifier, return_to FROM sso_logins \
             WHERE state = $1 AND created_at > now() - make_interval(mins => $2)",
        )
        .bind(state)
        .bind(LOGIN_TTL_MINUTES)
        .fetch_optional(db)
        .await?;
        let (stored, verifier, return_to) = pending
            .ok_or_else(|| AppError::invalid("auth.sso_expired", "sign-in expired, start again"))?;
        let presented = binding
            .map(binding_hash)
            .ok_or_else(|| AppError::invalid("auth.sso_binding", "sign-in binding missing"))?;
        if !constant_time_eq(&stored, &presented) {
            return Err(AppError::invalid(
                "auth.sso_binding",
                "sign-in binding does not match this browser",
            ));
        }
        let consumed: Option<(String, String)> = sqlx::query_as(
            "DELETE FROM sso_logins WHERE state = $1 AND created_at > now() - make_interval(mins => $2) \
             RETURNING pkce_verifier, return_to",
        )
        .bind(state)
        .bind(LOGIN_TTL_MINUTES)
        .fetch_optional(db)
        .await?;
        if consumed.is_none() {
            // A concurrent callback consumed the row between the check and the delete.
            return Err(AppError::invalid(
                "auth.sso_expired",
                "sign-in expired, start again",
            ));
        }
        let endpoints = self.endpoints().await?;
        let token: TokenResponse = self
            .http
            .post(endpoints.token.clone())
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", self.redirect_uri.as_str()),
                ("client_id", &self.cfg.client_id),
                ("client_secret", &self.client_secret),
                ("code_verifier", &verifier),
            ])
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(AppError::upstream)?
            .json()
            .await
            .map_err(AppError::upstream)?;
        let info: Value = self
            .http
            .get(endpoints.userinfo.clone())
            .bearer_auth(&token.access_token)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(AppError::upstream)?
            .json()
            .await
            .map_err(AppError::upstream)?;
        Ok((
            self.identity(&info)?,
            safe_return_to(&return_to, &self.redirect_uri, &self.base_path),
        ))
    }

    fn identity(&self, info: &Value) -> AppResult<Identity> {
        let subject = info["sub"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(AppError::Unauthorized)?;
        let login = info["preferred_username"]
            .as_str()
            .or(info["email"].as_str())
            .unwrap_or(subject);
        let groups = info[&self.cfg.groups_claim]
            .as_array()
            .filter(|groups| groups.iter().all(|g| g.as_str().is_some()));
        if !groups.is_some_and(|groups| {
            groups
                .iter()
                .any(|g| g.as_str() == Some(self.cfg.allowed_group.as_str()))
        }) {
            return Err(AppError::Forbidden);
        }
        Ok(Identity {
            issuer: self.cfg.issuer_url.as_str().to_owned(),
            subject: subject.to_owned(),
            login: login.to_owned(),
            name: info["name"].as_str().unwrap_or(login).to_owned(),
        })
    }
}

fn safe_return_to(value: &str, origin: &Url, base_path: &AdminBasePath) -> String {
    let panel_root = base_path.path("/");
    if value.starts_with('/')
        && !value.starts_with("//")
        && !value.contains('\\')
        && value.len() <= 2048
        && !value.chars().any(char::is_control)
        && let Ok(url) = origin.join(value)
        && url.origin() == origin.origin()
        && url.path().starts_with(&panel_root)
        && !url.path().starts_with("//")
        && !["%2f", "%5c", "%25"]
            .iter()
            .any(|separator| url.path().to_ascii_lowercase().contains(separator))
    {
        url[url::Position::BeforePath..].to_owned()
    } else {
        panel_root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> OidcSettings {
        OidcSettings {
            display_name: "SSO".into(),
            issuer_url: "https://idp.example/realms/x".parse().unwrap(),
            client_id: "starmin".into(),
            client_secret_file: "/dev/null".into(),
            groups_claim: "groups".into(),
            allowed_group: "/starmin".into(),
        }
    }

    #[test]
    fn group_admission_is_exact_and_strict() {
        let sso = Sso::new(
            &cfg(),
            &"https://panel.example.com".parse().unwrap(),
            &AdminBasePath::default(),
        )
        .unwrap();
        let identity = sso
            .identity(&serde_json::json!({"sub":"same", "groups":["/starmin", "/admins"]}))
            .unwrap();
        assert_eq!(identity.issuer, cfg().issuer_url.as_str());
        for groups in [
            serde_json::json!(null),
            serde_json::json!("/starmin"),
            serde_json::json!(["/other"]),
            serde_json::json!(["/starmin", 1]),
            serde_json::json!(["/starmin/subgroup"]),
        ] {
            assert_eq!(
                sso.identity(&serde_json::json!({"sub":"same", "groups":groups}))
                    .unwrap_err()
                    .code(),
                "auth.forbidden"
            );
        }
    }

    #[test]
    fn reserved_or_non_http_issuer_and_empty_admission_group_are_rejected() {
        let origin = "https://panel.example.com".parse().unwrap();
        for issuer in ["urn:starmin:local", "file:///identity"] {
            let mut cfg = cfg();
            cfg.issuer_url = issuer.parse().unwrap();
            assert!(Sso::new(&cfg, &origin, &AdminBasePath::default()).is_err());
        }
        for group in ["", "  "] {
            let mut cfg = cfg();
            cfg.allowed_group = group.into();
            assert!(Sso::new(&cfg, &origin, &AdminBasePath::default()).is_err());
        }
    }

    #[test]
    fn return_to_stays_inside() {
        let origin = "https://panel.example.com".parse().unwrap();
        let root = AdminBasePath::default();
        let admin = AdminBasePath::try_from("/admin".to_owned()).unwrap();
        assert_eq!(
            safe_return_to("/mailboxes/ko", &origin, &root),
            "/mailboxes/ko"
        );
        assert_eq!(
            safe_return_to("/admin/server?tab=logs#result", &origin, &admin),
            "/admin/server?tab=logs#result",
        );
        for invalid in [
            "//example.org/",
            "/path/..//example.org/",
            "https://example.org/",
            "/\\example.org",
            "/\n/example.org",
            "/\r/example.org",
        ] {
            assert_eq!(safe_return_to(invalid, &origin, &root), "/");
            assert_eq!(safe_return_to(invalid, &origin, &admin), "/admin/");
        }
        for outside in [
            "/account/",
            "/administration/",
            "/admin/../account",
            "/admin/%2e%2e/account",
            "/admin/%2f..%2faccount",
        ] {
            assert_eq!(safe_return_to(outside, &origin, &admin), "/admin/");
        }
    }

    #[test]
    fn binding_hash_is_a_sha256_of_the_secret() {
        let digest = binding_hash("binding-secret");
        assert_eq!(digest.len(), 32);
        assert_ne!(digest, binding_hash("binding-secret2"));
        // Known SHA-256 of the empty string, comparing hex text: proves this is SHA-256.
        let empty = binding_hash("");
        let expected = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let hex: String = empty.iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        });
        assert_eq!(hex, expected);
    }

    #[test]
    fn constant_time_eq_matches_only_equal_bytes() {
        assert!(constant_time_eq(b"", b""));
        assert!(constant_time_eq(&[1, 2, 3], &[1, 2, 3]));
        assert!(!constant_time_eq(&[1, 2, 3], &[1, 2, 4]));
        assert!(!constant_time_eq(&[1, 2, 3], &[1, 2]));
        assert!(!constant_time_eq(&[0], &[1]));
        // The same binding hashed for storage and for presentation compares equal.
        assert!(constant_time_eq(&binding_hash("s"), &binding_hash("s"),));
    }
}

/// Binding, one-shot consumption and two-tab behaviour against a real PostgreSQL.
///
/// These run only when `DATABASE_URL` points at a scratch database with the migrations applied;
/// CI without a database skips them (the formatting, cookie and comparison logic is covered by
/// the pure unit tests above). Every test gets its own `state` value, so the rows do not
/// interfere and the tests can run in parallel.
#[cfg(test)]
mod database_tests {
    use super::*;
    use crate::config::OidcSettings;

    struct MockOidc {
        sso: Sso,
        profile: std::sync::Arc<tokio::sync::Mutex<Value>>,
        server: tokio::task::JoinHandle<()>,
    }

    impl MockOidc {
        async fn new(base_path: &AdminBasePath) -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let issuer = format!("http://{}", listener.local_addr().unwrap());
            let profile = std::sync::Arc::new(tokio::sync::Mutex::new(
                serde_json::json!({"sub":random_token(), "preferred_username":"support", "groups":["/starmin", "/admins"]}),
            ));
            let discovery = serde_json::json!({"authorization_endpoint":format!("{issuer}/authorize"), "token_endpoint":format!("{issuer}/token"), "userinfo_endpoint":format!("{issuer}/userinfo")});
            let expected_callback = format!(
                "https://panel.example.com{}",
                base_path.path("/api/v1/auth/sso/callback")
            );
            let router = axum::Router::new()
                .route(
                    "/.well-known/openid-configuration",
                    axum::routing::get(move || {
                        let discovery = discovery.clone();
                        async move { axum::Json(discovery) }
                    }),
                )
                .route(
                    "/token",
                    axum::routing::post(
                        move |axum::Form(form): axum::Form<
                            std::collections::HashMap<String, String>,
                        >| async move {
                            assert_eq!(form["grant_type"], "authorization_code");
                            assert_ne!(form["code_verifier"].len(), 0);
                            assert_eq!(form["redirect_uri"], expected_callback);
                            axum::Json(serde_json::json!({"access_token":"mock-token"}))
                        },
                    ),
                )
                .route(
                    "/userinfo",
                    axum::routing::get({
                        let profile = profile.clone();
                        move || {
                            let profile = profile.clone();
                            async move { axum::Json(profile.lock().await.clone()) }
                        }
                    }),
                );
            let server = tokio::spawn(async move {
                axum::serve(listener, router).await.unwrap();
            });
            let cfg = OidcSettings {
                display_name: "SSO".into(),
                issuer_url: issuer.parse().unwrap(),
                client_id: "starmin".into(),
                client_secret_file: "/dev/null".into(),
                groups_claim: "groups".into(),
                allowed_group: "/starmin".into(),
            };
            let sso = Sso::new(
                &cfg,
                &"https://panel.example.com".parse().unwrap(),
                base_path,
            )
            .unwrap();
            Self {
                sso,
                profile,
                server,
            }
        }
    }

    impl Drop for MockOidc {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    #[tokio::test]
    async fn mock_oidc_admission_never_grants_roles_and_known_users_still_need_the_group() {
        let Some(db) = pool().await else { return };
        let base = AdminBasePath::try_from("/admin".to_owned()).unwrap();
        let mock = MockOidc::new(&base).await;
        let sso = &mock.sso;
        let profile = &mock.profile;
        let first = sso.start(&db, "/admin/access?view=users").await.unwrap();
        assert!(
            first
                .authorize_url
                .query_pairs()
                .any(|(key, value)| key == "code_challenge_method" && value == "S256")
        );
        assert!(first.authorize_url.query_pairs().any(|(key, value)| {
            key == "redirect_uri"
                && value == "https://panel.example.com/admin/api/v1/auth/sso/callback"
        }));
        let (identity, return_to) = sso
            .finish(&db, "code", &first.state, Some(&first.binding))
            .await
            .unwrap();
        assert_eq!(return_to, "/admin/access?view=users");
        let id = crate::auth::admit_sso(&db, &identity).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT role FROM users WHERE id = $1")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap(),
            "observer"
        );
        assert_eq!(
            sso.finish(&db, "code", &first.state, Some(&first.binding))
                .await
                .unwrap_err()
                .code(),
            "auth.sso_expired"
        );
        sqlx::query("UPDATE users SET role = 'operator' WHERE id = $1")
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
        let second = sso.start(&db, "/").await.unwrap();
        let (identity, _) = sso
            .finish(&db, "code", &second.state, Some(&second.binding))
            .await
            .unwrap();
        assert_eq!(crate::auth::admit_sso(&db, &identity).await.unwrap(), id);
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT role FROM users WHERE id = $1")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap(),
            "operator"
        );
        profile.lock().await["groups"] = serde_json::json!(["/admins"]);
        let denied = sso.start(&db, "/").await.unwrap();
        assert_eq!(
            sso.finish(&db, "code", &denied.state, Some(&denied.binding))
                .await
                .unwrap_err()
                .code(),
            "auth.forbidden"
        );
        profile.lock().await["groups"] = serde_json::json!(["/starmin"]);
        sqlx::query("UPDATE users SET disabled = true WHERE id = $1")
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
        let disabled = sso.start(&db, "/").await.unwrap();
        let (identity, _) = sso
            .finish(&db, "code", &disabled.state, Some(&disabled.binding))
            .await
            .unwrap();
        assert_eq!(
            crate::auth::admit_sso(&db, &identity)
                .await
                .unwrap_err()
                .code(),
            "auth.forbidden"
        );
    }

    /// An `Sso` whose IdP is unreachable: none of these tests may reach it.
    fn sso() -> Sso {
        let cfg = OidcSettings {
            display_name: "SSO".into(),
            issuer_url: "https://idp.example.com/realms/x".parse().unwrap(),
            client_id: "starmin".into(),
            client_secret_file: "/dev/null".into(),
            groups_claim: "groups".into(),
            allowed_group: "/starmin".into(),
        };
        Sso::new(
            &cfg,
            &"https://panel.example.com".parse().unwrap(),
            &AdminBasePath::default(),
        )
        .unwrap()
    }

    /// A pool for these tests, or `None` when `DATABASE_URL` is unset. Each test then returns
    /// early, so CI without a database skips them instead of failing.
    async fn pool() -> Option<PgPool> {
        let url = std::env::var("DATABASE_URL").ok()?;
        let pool = PgPool::connect(&url)
            .await
            .expect("connect to DATABASE_URL");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("run migrations");
        Some(pool)
    }

    /// Insert a fresh pending row; the unique state makes reruns idempotent.
    async fn pending(db: &PgPool, state: &str, binding: &str, return_to: &str) {
        sqlx::query("DELETE FROM sso_logins WHERE state = $1")
            .bind(state)
            .execute(db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO sso_logins (state, pkce_verifier, return_to, binding_hash) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(state)
        .bind("verifier")
        .bind(return_to)
        .bind(binding_hash(binding))
        .execute(db)
        .await
        .unwrap();
    }

    async fn row_count(db: &PgPool, state: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM sso_logins WHERE state = $1")
            .bind(state)
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn binding_migration_invalidates_old_pending_flows_and_requires_a_binding() {
        let Some(db) = pool().await else { return };
        let mut tx = db.begin().await.unwrap();
        sqlx::raw_sql(
            "CREATE TEMP TABLE sso_logins (state TEXT PRIMARY KEY, pkce_verifier TEXT NOT NULL, \
             return_to TEXT NOT NULL, created_at TIMESTAMPTZ NOT NULL DEFAULT now()); \
             INSERT INTO sso_logins (state, pkce_verifier, return_to) VALUES ('old-flow', 'verifier', '/')",
        ).execute(&mut *tx).await.unwrap();
        sqlx::raw_sql(include_str!("../../migrations/0003_sso_binding.sql"))
            .execute(&mut *tx)
            .await
            .unwrap();
        let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM sso_logins")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(
            remaining, 0,
            "unbound pre-migration sign-ins must be invalidated"
        );
        let error = sqlx::query(
            "INSERT INTO sso_logins (state, pkce_verifier, return_to) VALUES ('missing-binding', 'verifier', '/')",
        ).execute(&mut *tx).await.expect_err("new pending rows must require a binding");
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("23502")
        );
        tx.rollback().await.unwrap();
    }

    /// RED regression: a callback that carries the attacker's `state` in a browser without the
    /// matching binding must be declined *and* must leave the pending row untouched and must not
    /// trade the code. Before the binding was checked, `finish` deleted the row and called the
    /// IdP — this test is the regression guard for the session swap.
    #[tokio::test]
    async fn callback_with_the_attacker_state_but_no_binding_is_declined_and_keeps_the_row() {
        let Some(db) = pool().await else {
            return;
        };
        let state = "regression-attacker-state";
        pending(&db, state, "victim-binding", "/").await;

        let error = sso()
            .finish(&db, "attacker-code", state, None)
            .await
            .expect_err("a callback without the binding must be declined");
        assert_eq!(error.code(), "auth.sso_binding");

        // The legitimate browser can still complete: the row was not consumed and no code was
        // traded (the IdP host is unreachable — a token exchange would have surfaced as an
        // `Upstream` error, not `auth.sso_binding`).
        assert_eq!(
            row_count(&db, state).await,
            1,
            "the pending row must survive"
        );
    }

    #[tokio::test]
    async fn callback_with_a_mismatched_binding_is_declined_and_keeps_the_row() {
        let Some(db) = pool().await else {
            return;
        };
        let state = "regression-mismatch-state";
        pending(&db, state, "real-binding", "/").await;

        let error = sso()
            .finish(&db, "attacker-code", state, Some("forged-binding"))
            .await
            .expect_err("a mismatched binding must be declined");
        assert_eq!(error.code(), "auth.sso_binding");
        assert_eq!(
            row_count(&db, state).await,
            1,
            "the pending row must survive"
        );
    }

    #[tokio::test]
    async fn callback_with_the_wrong_binding_does_not_cancel_the_real_browser() {
        let Some(db) = pool().await else {
            return;
        };
        let state = "regression-two-tabs-state";
        pending(&db, state, "first-tab-binding", "/mailboxes").await;

        // A forged callback first…
        assert!(
            sso()
                .finish(&db, "attacker-code", state, Some("other"))
                .await
                .is_err()
        );
        // …must not stop the real flow from consuming the row. The IdP is unreachable, so the
        // real flow fails at the exchange — but only *after* consuming the row.
        let exchange = sso()
            .finish(&db, "real-code", state, Some("first-tab-binding"))
            .await;
        assert!(
            matches!(exchange, Err(AppError::Upstream(_))),
            "the matched binding must consume the row and reach the exchange, got {exchange:?}"
        );
        assert_eq!(
            row_count(&db, state).await,
            0,
            "the row must be consumed once"
        );
    }

    #[tokio::test]
    async fn unknown_or_expired_state_is_declined() {
        let Some(db) = pool().await else {
            return;
        };
        let error = sso()
            .finish(&db, "code", "never-started", Some("binding"))
            .await
            .expect_err("an unknown state must be declined");
        assert_eq!(error.code(), "auth.sso_expired");
    }

    /// Two tabs started in one browser: each is its own state + binding; one tab completing (or
    /// being forged) never invalidates the other tab's pending row.
    #[tokio::test]
    async fn a_second_tab_does_not_invalidate_the_first() {
        let Some(db) = pool().await else {
            return;
        };
        pending(&db, "tab-one", "binding-one", "/one").await;
        pending(&db, "tab-two", "binding-two", "/two").await;

        // Tab two's binding does not help tab one's state, and vice versa.
        assert!(
            sso()
                .finish(&db, "code", "tab-one", Some("binding-two"))
                .await
                .is_err()
        );
        assert_eq!(row_count(&db, "tab-one").await, 1);
        assert_eq!(row_count(&db, "tab-two").await, 1);

        // Completing tab two leaves tab one pending.
        let _ = sso()
            .finish(&db, "code", "tab-two", Some("binding-two"))
            .await;
        assert_eq!(row_count(&db, "tab-two").await, 0);
        assert_eq!(row_count(&db, "tab-one").await, 1);
    }
}
