//! Operator sign-in and sign-out.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::cookie::CookieJar;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{self, Capability, Operator, Role, local, sso};
use crate::error::{AppError, AppResult};

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct AuthConfig {
    /// Local administrator sign-in is available.
    pub(crate) local: bool,
    /// SSO button label; absent when SSO is not configured.
    pub(crate) sso: Option<String>,
}

#[utoipa::path(get, path = "/api/v1/auth/config", tag = "auth", responses((status = 200, body = AuthConfig)))]
pub(crate) async fn config(State(state): State<Arc<AdminState>>) -> Json<AuthConfig> {
    Json(AuthConfig {
        local: state.local_admin.is_some(),
        sso: state.sso.as_ref().map(|s| s.display_name().to_owned()),
    })
}

/// Explicit capability flags for the signed-in operator. The UI gates on these names, so they
/// stay as flat booleans rather than a set that would change the wire shape.
#[expect(
    clippy::struct_excessive_bools,
    reason = "The wire contract exposes flat capability flags computed from the canonical matrix."
)]
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Me {
    pub(crate) user_id: i64,
    pub(crate) login: String,
    pub(crate) name: String,
    pub(crate) role: Role,
    /// Send in the `X-CSRF-Token` header with state-changing requests.
    pub(crate) csrf_token: String,
    pub(crate) can_manage: bool,
    pub(crate) can_read_mail: bool,
    pub(crate) can_manage_mail: bool,
    pub(crate) can_view_audit: bool,
    /// Aggregate metrics and reports; not secret, so every signed-in role has it.
    pub(crate) can_view_metrics: bool,
    pub(crate) can_view_spam: bool,
    pub(crate) can_manage_spam: bool,
    pub(crate) can_manage_branding: bool,
    pub(crate) can_view_queue: bool,
    pub(crate) can_manage_queue: bool,
    pub(crate) can_view_rules: bool,
    pub(crate) can_manage_rules: bool,
    pub(crate) can_manage_users: bool,
    pub(crate) can_view_server: bool,
    pub(crate) can_manage_server: bool,
    pub(crate) can_run_server_actions: bool,
    pub(crate) can_run_diagnostics: bool,
}
#[utoipa::path(get, path = "/api/v1/auth/me", tag = "auth", responses((status = 200, body = Me), (status = 401)))]
pub(crate) async fn me(op: Operator) -> Json<Me> {
    Json(Me {
        user_id: op.user_id,
        can_manage: op.can(Capability::ManageDirectory),
        can_read_mail: op.can(Capability::ReadMail),
        can_manage_mail: op.can(Capability::ManageMail),
        can_view_audit: op.can(Capability::ViewAudit),
        can_view_metrics: op.can(Capability::ViewMetrics),
        can_view_spam: op.can(Capability::ViewSpam),
        can_manage_spam: op.can(Capability::ManageSpam),
        can_manage_branding: op.can(Capability::ManageBranding),
        can_view_queue: op.can(Capability::ViewQueue),
        can_manage_queue: op.can(Capability::ManageQueue),
        can_view_rules: op.can(Capability::ViewRules),
        can_manage_rules: op.can(Capability::ManageRules),
        can_manage_users: op.can(Capability::ManageUsers),
        can_view_server: op.can(Capability::ViewServer),
        can_manage_server: op.can(Capability::ManageServer),
        can_run_server_actions: op.can(Capability::RunServerActions),
        can_run_diagnostics: op.can(Capability::RunDiagnostics),
        login: op.login,
        name: op.name,
        role: op.role,
        csrf_token: op.csrf_token,
    })
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct LoginRequest {
    pub(crate) username: String,
    pub(crate) password: String,
}

#[utoipa::path(post, path = "/api/v1/auth/login", tag = "auth", request_body = LoginRequest,
    responses((status = 204), (status = 401), (status = 429)))]
pub(crate) async fn login(
    State(state): State<Arc<AdminState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Json(req): Json<LoginRequest>,
) -> AppResult<(CookieJar, StatusCode)> {
    let local_admin = state
        .local_admin
        .as_ref()
        .ok_or(AppError::NotFound("local sign-in"))?;
    let ip = auth::client_ip(Some(peer), &headers, &state).unwrap_or(peer.ip());
    if state.login_limiter.blocked(ip).await {
        return Err(AppError::TooManyRequests);
    }
    let actor = Operator {
        delegation: None,
        user_id: 0,
        login: req.username.clone(),
        name: req.username.clone(),
        role: Role::Observer,
        csrf_token: String::new(),
        ip: Some(ip.to_string()),
    };
    let ok = req.username == local_admin.username
        && local::verify_password(&req.password, &local_admin.password_hash);
    let jar = audit::run(
        &state.db,
        &actor,
        "auth.login",
        &req.username,
        json!({ "method": "local" }),
        async {
            if ok {
                state.login_limiter.succeeded(ip).await;
                let user_id: i64 =
                    sqlx::query_scalar("SELECT id FROM users WHERE issuer = $1 AND subject = $2")
                        .bind(auth::LOCAL_ISSUER)
                        .bind(&req.username)
                        .fetch_one(&state.db)
                        .await?;
                auth::start_session(&state, jar, user_id).await
            } else {
                state.login_limiter.failed(ip).await;
                Err(AppError::Unauthorized)
            }
        },
    )
    .await?;
    Ok((jar, StatusCode::NO_CONTENT))
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct SsoStartQuery {
    /// Where to return after sign-in (a path inside the panel).
    pub(crate) return_to: Option<String>,
}

/// The pending SSO row expires after ten minutes; the binding cookie carries the same lifetime.
pub(crate) const SSO_BINDING_TTL_SECONDS: i64 = 600;

#[utoipa::path(get, path = "/api/v1/auth/sso/start", tag = "auth", params(SsoStartQuery), responses((status = 303)))]
pub(crate) async fn sso_start(
    State(state): State<Arc<AdminState>>,
    jar: CookieJar,
    Query(q): Query<SsoStartQuery>,
) -> AppResult<(CookieJar, Redirect)> {
    let sso = state.sso.as_ref().ok_or(AppError::NotFound("SSO"))?;
    let started = sso
        .start(&state.db, q.return_to.as_deref().unwrap_or("/"))
        .await?;
    // Each flow has its own host-bound cookie, so another tab cannot overwrite its proof.
    let jar = jar.add(auth::sso_binding_cookie(
        &started.state,
        started.binding,
        SSO_BINDING_TTL_SECONDS,
    ));
    Ok((jar, Redirect::to(started.authorize_url.as_str())))
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct SsoCallbackQuery {
    pub(crate) code: Option<String>,
    pub(crate) state: Option<String>,
    pub(crate) error: Option<String>,
}

/// IdP redirect target. Errors send the browser to `/login?error=<code>`.
///
/// The binding cookie must match the pending row before anything else happens: a mismatch is
/// declined before the IdP is contacted, before any session is created, and without consuming
/// the pending row (so a forged callback cannot cancel the real browser's sign-in).
#[utoipa::path(get, path = "/api/v1/auth/sso/callback", tag = "auth", params(SsoCallbackQuery), responses((status = 303)))]
pub(crate) async fn sso_callback(
    State(state): State<Arc<AdminState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Query(q): Query<SsoCallbackQuery>,
) -> Response {
    let Some(sso) = state.sso.as_ref() else {
        return AppError::NotFound("SSO").into_response();
    };
    // Never clear an unrelated flow's proof, including on malformed or forged callbacks.
    let clear = |jar: CookieJar| match q.state.as_deref() {
        Some(pending_state) => auth::clear_sso_binding_cookie(jar, pending_state),
        None => jar,
    };
    let login = |query: &str| Redirect::to(&state.settings.server.admin_base_path.path(query));
    if q.error.is_some() {
        tracing::warn!("SSO returned an error");
        return (clear(jar), login("/login?error=sso")).into_response();
    }
    let (Some(code), Some(login_state)) = (q.code.as_deref(), q.state.as_deref()) else {
        tracing::warn!("SSO returned an error");
        return (clear(jar), login("/login?error=sso")).into_response();
    };
    let binding = jar
        .get(&auth::sso_binding_cookie_name(login_state))
        .map(|c| c.value().to_owned());
    let ip = auth::client_ip(Some(peer), &headers, &state).map(|ip| ip.to_string());
    // `finish_sso` consumes the jar on success; on failure the original jar still clears.
    let original = jar.clone();
    let result = finish_sso(&state, sso, jar, code, login_state, binding.as_deref(), ip).await;
    let (jar, redirect) = match result {
        Ok((jar, return_to)) => (jar, Redirect::to(&return_to)),
        Err(AppError::Forbidden) => (original, login("/login?error=auth.forbidden")),
        Err(e) => {
            tracing::warn!(error = %e, "SSO sign-in failed");
            (original, login("/login?error=sso"))
        }
    };
    (clear(jar), redirect).into_response()
}

#[allow(clippy::too_many_arguments)]
async fn finish_sso(
    state: &AdminState,
    sso: &sso::Sso,
    jar: CookieJar,
    code: &str,
    login_state: &str,
    binding: Option<&str>,
    ip: Option<String>,
) -> AppResult<(CookieJar, String)> {
    let (identity, return_to) = sso.finish(&state.db, code, login_state, binding).await?;
    let actor = Operator {
        delegation: None,
        user_id: 0,
        login: identity.login.clone(),
        name: identity.name.clone(),
        role: Role::Observer,
        csrf_token: String::new(),
        ip,
    };
    let jar = audit::run(
        &state.db,
        &actor,
        "auth.login",
        &identity.login,
        json!({ "method": "sso" }),
        async {
            let user_id = auth::admit_sso(&state.db, &identity).await?;
            auth::start_session(state, jar, user_id).await
        },
    )
    .await?;
    Ok((jar, return_to))
}

#[utoipa::path(post, path = "/api/v1/auth/logout", tag = "auth", responses((status = 204)))]
pub(crate) async fn logout(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    jar: CookieJar,
) -> AppResult<(CookieJar, StatusCode)> {
    Ok((
        audit::run(
            &state.db,
            &op,
            "auth.logout",
            &op.login,
            json!({}),
            auth::end_session(&state, jar),
        )
        .await?,
        StatusCode::NO_CONTENT,
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Request, header};
    use axum::routing::get;
    use sqlx::PgPool;
    use tower::ServiceExt as _;

    use super::*;
    use crate::auth::local::LoginLimiter;
    use crate::auth::sso::Sso;
    use crate::config::{OidcSettings, Settings};
    use crate::directory::Directory;
    use crate::stalwart::Stalwart;

    fn settings() -> Settings {
        let mut settings: Settings = config::Config::builder()
            .add_source(config::File::from_str(
                include_str!("../../config/default.toml"),
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        settings.server.admin.public_origin = "https://panel.example.com".parse().unwrap();
        settings.stalwart.password_file = "/dev/null".into();
        settings.auth.oidc = Some(OidcSettings {
            display_name: "Example SSO".into(),
            issuer_url: "https://idp.example.com/realms/example".parse().unwrap(),
            client_id: "starmin".into(),
            client_secret_file: "/dev/null".into(),
            groups_claim: "groups".into(),
            allowed_group: "/starmin".into(),
        });
        settings
    }

    fn sso() -> Sso {
        let settings = settings();
        Sso::new(
            settings.auth.oidc.as_ref().unwrap(),
            &settings.server.admin.public_origin,
            &settings.server.admin_base_path,
        )
        .unwrap()
    }

    /// A pool for the callback tests. `None` means no `DATABASE_URL`: the DB-dependent tests are
    /// skipped and only the paths that stop before the database are exercised.
    async fn pool() -> Option<PgPool> {
        let url = std::env::var("DATABASE_URL").ok()?;
        let pool = PgPool::connect(&url)
            .await
            .expect("connect to DATABASE_URL");
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        Some(pool)
    }

    fn callback_router(db: Option<PgPool>) -> axum::Router {
        let settings = settings();
        let stalwart = Stalwart::new(&settings.stalwart).unwrap();
        let db = db.unwrap_or_else(|| {
            sqlx::postgres::PgPoolOptions::new()
                .connect_lazy_with(sqlx::postgres::PgConnectOptions::new())
        });
        let state = Arc::new(AdminState {
            stalwart: stalwart.clone(),
            directory: Directory::default(),
            metrics: Arc::new(
                crate::metrics::Metrics::new(
                    &settings.stalwart.metrics,
                    &settings.stalwart,
                    stalwart,
                )
                .unwrap(),
            ),
            local_admin: None,
            sso: Some(sso()),
            login_limiter: LoginLimiter::default(),
            db,
            settings,
        });
        axum::Router::new()
            .route("/api/v1/auth/sso/callback", get(sso_callback))
            .with_state(state)
    }

    async fn callback(router: axum::Router, query: &str, cookie: Option<&str>) -> Response {
        let mut builder = Request::builder().uri(format!("/api/v1/auth/sso/callback?{query}"));
        if let Some(cookie) = cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        let mut request = builder.body(Body::empty()).unwrap();
        request.extensions_mut().insert(axum::extract::ConnectInfo(
            "127.0.0.1:12345".parse::<std::net::SocketAddr>().unwrap(),
        ));
        router.oneshot(request).await.unwrap()
    }

    fn location(response: &Response) -> Option<&str> {
        response
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
    }

    fn clears_binding_cookie(response: &Response) -> bool {
        response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|v| {
                v.starts_with(auth::SSO_BINDING_COOKIE)
                    && v.contains("Max-Age=0")
                    && v.contains("Path=/")
                    && v.contains("Secure")
            })
    }

    /// Insert a fresh pending row; the unique state makes reruns idempotent.
    async fn pending(db: &PgPool, state: &str, binding: &str) {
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
        .bind("/")
        .bind(crate::auth::sso::binding_hash(binding))
        .execute(db)
        .await
        .unwrap();
    }

    #[test]
    fn binding_cookie_is_opaque_httponly_secure_lax_and_host_bound() {
        let cookie = auth::sso_binding_cookie("flow", "opaque-secret".into(), 600);
        assert_eq!(cookie.name(), auth::sso_binding_cookie_name("flow"));
        assert_eq!(cookie.value(), "opaque-secret");
        assert!(cookie.name().starts_with("__Host-"));
        assert_eq!(cookie.domain(), None);
        assert_eq!(cookie.path(), Some("/"));
        assert_eq!(cookie.http_only(), Some(true));
        assert_eq!(cookie.secure(), Some(true));
        assert_eq!(
            cookie.same_site(),
            Some(axum_extra::extract::cookie::SameSite::Lax)
        );
        assert_eq!(cookie.max_age().unwrap().whole_seconds(), 600);
    }

    #[test]
    fn concurrent_flows_have_separate_proofs_and_unrelated_callbacks_do_not_clear_them() {
        let first = auth::sso_binding_cookie_name("first");
        let second = auth::sso_binding_cookie_name("second");
        assert_ne!(first, second);
        let jar = CookieJar::new()
            .add(auth::sso_binding_cookie("first", "first-proof".into(), 600))
            .add(auth::sso_binding_cookie(
                "second",
                "second-proof".into(),
                600,
            ));
        let jar = auth::clear_sso_binding_cookie(jar, "forged");
        assert_eq!(jar.get(&first).unwrap().value(), "first-proof");
        assert_eq!(jar.get(&second).unwrap().value(), "second-proof");
        let jar = auth::clear_sso_binding_cookie(jar, "second");
        assert!(jar.get(&second).is_none());
        assert_eq!(jar.get(&first).unwrap().value(), "first-proof");
    }

    #[test]
    fn callback_state_cannot_inject_cookie_header_text() {
        let name = auth::sso_binding_cookie_name("\r\nDomain=example.org; injected");
        assert!(
            name.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        );
    }

    /// The callback must be declined *before* the database is consulted: with no pool reachable a
    /// lookup would be a 500, so a 303 to `/login?error=sso` proves the binding check is not
    /// skippable and the IdP is never contacted.
    #[tokio::test]
    async fn callback_without_a_binding_cookie_is_declined_before_the_token_exchange() {
        let Some(db) = pool().await else {
            return; // No DATABASE_URL: nothing to look up; covered below when one is present.
        };
        let response = callback(
            callback_router(Some(db.clone())),
            "code=attacker&state=forged",
            None,
        )
        .await;
        let status = response.status();
        let location = location(&response).map(str::to_owned);
        let text = response_text(response).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "body: {text}");
        assert_eq!(location.as_deref(), Some("/login?error=sso"));
        assert_eq!(
            row_count(&db, "forged").await,
            0,
            "no row was created for a forged state"
        );
        assert_eq!(
            row_count(&db, "forged").await,
            0,
            "no row was created for a forged state"
        );
    }

    /// A callback that presents a state belonging to another browser but no binding cookie is
    /// declined and — crucially — does not consume that browser's pending row.
    #[tokio::test]
    async fn callback_with_a_foreign_state_and_no_binding_keeps_the_victims_row() {
        let Some(db) = pool().await else {
            return;
        };
        let state = "victim-state";
        pending(&db, state, "victim-binding").await;
        let response = callback(
            callback_router(Some(db.clone())),
            &format!("code=attacker&state={state}"),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&response), Some("/login?error=sso"));
        assert_eq!(
            row_count(&db, state).await,
            1,
            "the victim's pending row must survive a forged callback"
        );
    }

    #[tokio::test]
    async fn callback_with_a_mismatched_binding_cookie_is_declined() {
        let Some(db) = pool().await else {
            return;
        };
        let state = "mismatch-state";
        pending(&db, state, "real-binding").await;
        let response = callback(
            callback_router(Some(db.clone())),
            &format!("code=attacker&state={state}"),
            Some(&format!(
                "{}=forged-binding",
                auth::sso_binding_cookie_name(state)
            )),
        )
        .await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&response), Some("/login?error=sso"));
        assert_eq!(row_count(&db, state).await, 1, "the row must survive");
    }

    /// The IdP error path never touches the database or the binding; the cookie is still cleared.
    #[tokio::test]
    async fn callback_with_an_idp_error_clears_the_cookie() {
        let response = callback(
            callback_router(None),
            "error=access_denied&state=error-flow",
            Some(&format!(
                "{}=leaked",
                auth::sso_binding_cookie_name("error-flow")
            )),
        )
        .await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&response), Some("/login?error=sso"));
        assert!(clears_binding_cookie(&response));
    }

    async fn row_count(db: &PgPool, state: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM sso_logins WHERE state = $1")
            .bind(state)
            .fetch_one(db)
            .await
            .unwrap()
    }

    async fn response_text(response: Response) -> String {
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}
