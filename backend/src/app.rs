//! Application state and the HTTP router.

use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::extract::{OriginalUri, Request, State};
use axum::http::{
    HeaderValue,
    header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, HOST, ORIGIN, X_CONTENT_TYPE_OPTIONS},
};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeader;
use tower_http::trace::TraceLayer;

use crate::auth::local::LoginLimiter;
use crate::auth::sso::Sso;
use crate::auth::user::UserAuth;
use crate::config::{AdminBasePath, Settings, SurfaceSettings, UserSettings, read_secret};
use crate::directory::Directory;
use crate::error::AppError;
use crate::jmap::JmapTransport;
use crate::metrics::{Metrics, MetricsSource};
use crate::routes;
use crate::stalwart::Stalwart;

pub(crate) struct AdminState {
    pub(crate) settings: Settings,
    pub(crate) db: PgPool,
    pub(crate) stalwart: Stalwart,
    pub(crate) directory: Directory,
    pub(crate) metrics: Arc<dyn MetricsSource>,
    pub(crate) local_admin: Option<LocalAdmin>,
    pub(crate) sso: Option<Sso>,
    pub(crate) login_limiter: LoginLimiter,
}

/// User handlers receive only this projection, never the administrative state.
pub(crate) struct UserState {
    pub(crate) settings: UserSettings,
    pub(crate) db: PgPool,
    pub(crate) jmap: JmapTransport,
    pub(crate) auth: Option<UserAuth>,
}

impl UserState {
    pub(crate) fn new(
        settings: UserSettings,
        db: PgPool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let jmap = JmapTransport::new(&settings.upstream)?;
        let auth = settings
            .auth
            .as_ref()
            .map(|cfg| UserAuth::new(cfg, &settings.server.public_origin))
            .transpose()?;
        Ok(Self {
            settings,
            db,
            jmap,
            auth,
        })
    }
}

pub(crate) struct LocalAdmin {
    pub(crate) username: String,
    pub(crate) password_hash: String,
}

impl AdminState {
    pub(crate) async fn new(settings: Settings) -> Result<Self, Box<dyn std::error::Error>> {
        let db_cfg = &settings.database;
        let db = PgPoolOptions::new()
            .max_connections(10)
            .connect_with(
                PgConnectOptions::new()
                    .host(&db_cfg.host)
                    .port(db_cfg.port)
                    .database(&db_cfg.name)
                    .username(&db_cfg.user)
                    .password(&read_secret(&db_cfg.password_file)?),
            )
            .await?;
        sqlx::migrate!("./migrations").run(&db).await?;
        let local_admin = match &settings.auth.local_admin {
            Some(cfg) => Some(LocalAdmin {
                username: cfg.username.clone(),
                password_hash: read_secret(&cfg.password_hash_file)?,
            }),
            None => None,
        };
        let sso = settings
            .auth
            .oidc
            .as_ref()
            .map(|cfg| {
                Sso::new(
                    cfg,
                    &settings.server.admin.public_origin,
                    &settings.server.admin_base_path,
                )
            })
            .transpose()?;
        if local_admin.is_none() && sso.is_none() {
            return Err(
                "neither a local administrator nor SSO is configured: nobody could sign in".into(),
            );
        }
        crate::auth::reconcile_local_admin(
            &db,
            local_admin.as_ref().map(|admin| admin.username.as_str()),
        )
        .await?;
        let stalwart = Stalwart::new(&settings.stalwart)?;
        let metrics = Arc::new(Metrics::new(
            &settings.stalwart.metrics,
            &settings.stalwart,
            stalwart.clone(),
        )?);
        Ok(Self {
            stalwart,
            directory: Directory::default(),
            metrics,
            local_admin,
            sso,
            login_limiter: LoginLimiter::default(),
            db,
            settings,
        })
    }
}

pub(crate) fn router(state: Arc<AdminState>) -> Router {
    let server = &state.settings.server;
    let base = server.admin_base_path.clone();
    let surface = server.admin.clone();
    let mut app = routes::api(state.clone());
    // An empty static root means this SPA is served elsewhere.
    if let Some(dir) = state
        .settings
        .server
        .admin
        .static_dir
        .as_ref()
        .filter(|d| !d.as_os_str().is_empty())
    {
        app = app.fallback_service(static_ui(dir, &base));
    }
    let app = app.with_state(state);
    let app = if base.prefix().is_empty() {
        app
    } else {
        let entry = base.path("/");
        let canonical = entry.clone();
        Router::new()
            .route(
                base.prefix(),
                get(move |OriginalUri(uri): OriginalUri| async move {
                    let location = match uri.query() {
                        Some(query) => format!("{canonical}?{query}"),
                        None => canonical,
                    };
                    Redirect::permanent(&location)
                }),
            )
            .nest(&entry, app)
    };
    // OAuth codes and state live in the query string; never put them in request spans.
    app.layer(middleware::from_fn_with_state(OriginBoundary {
        surface,
        delegated_api_path: Some(base.path("/api/v1/")),
    }, origin_boundary))
    .layer(TraceLayer::new_for_http().make_span_with(
        |request: &axum::http::Request<axum::body::Body>| {
            tracing::info_span!("http_request", method = %request.method(), path = request.uri().path())
        },
    ))
}

pub(crate) fn user_router(state: Arc<UserState>) -> Router {
    let mut app = routes::user_api();
    if let Some(dir) = state
        .settings
        .server
        .static_dir
        .as_ref()
        .filter(|dir| !dir.as_os_str().is_empty())
    {
        app = app.fallback_service(user_static_ui(dir));
    }
    app.layer(middleware::from_fn_with_state(OriginBoundary {
        surface: state.settings.server.clone(),
        delegated_api_path: None,
    }, origin_boundary))
        .layer(TraceLayer::new_for_http().make_span_with(|request: &axum::http::Request<axum::body::Body>| {
            tracing::info_span!("user_http_request", method = %request.method(), path = request.uri().path())
        }))
        .with_state(state)
}

/// Only the user SPA's known routes may fall back to its entry point.
/// Unknown/admin routes and upstream OAuth/JMAP/DAV paths never receive HTML.
fn user_static_ui(dir: &Path) -> Router {
    let index = SetResponseHeader::overriding(
        ServeFile::new(dir.join("index.html")),
        CACHE_CONTROL,
        HeaderValue::from_static("no-cache"),
    );
    Router::new()
        .route_service("/", index.clone())
        .route_service("/index.html", index.clone())
        .route_service("/sign-in", index.clone())
        .route_service("/mail", index.clone())
        .route_service("/contacts", index.clone())
        .route_service("/calendar", index.clone())
        .route_service("/preferences", index.clone())
        .route_service("/rules", index)
        // The one public asset outside `/assets`: the default tab icon before the branding
        // document resolves. Every other unknown path stays a 404.
        .route_service("/favicon.svg", ServeFile::new(dir.join("favicon.svg")))
        .nest_service("/assets", ServeDir::new(dir.join("assets")))
}

#[derive(Clone)]
struct OriginBoundary {
    surface: SurfaceSettings,
    delegated_api_path: Option<String>,
}

async fn origin_boundary(
    State(boundary): State<OriginBoundary>,
    request: Request,
    next: Next,
) -> Response {
    let settings = boundary.surface;
    let expected = settings.public_origin.authority();
    let host = request
        .headers()
        .get(HOST)
        .and_then(|value| value.to_str().ok());
    if host != Some(expected)
        || request.headers().get_all(HOST).iter().count() != 1
        || request.headers().get_all(ORIGIN).iter().count() > 1
    {
        return AppError::Forbidden.into_response();
    }
    if let Some(origin) = request.headers().get(ORIGIN) {
        if origin.to_str().ok()
            != Some(
                settings
                    .public_origin
                    .origin()
                    .ascii_serialization()
                    .as_str(),
            )
        {
            return AppError::Forbidden.into_response();
        }
    } else if !(matches!(
        *request.method(),
        axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS
    ) || (boundary
        .delegated_api_path
        .as_deref()
        .is_some_and(|path| request.uri().path().starts_with(path))
        && request
            .headers()
            .contains_key(axum::http::header::AUTHORIZATION)))
    {
        return AppError::Forbidden.into_response();
    }
    // An absent Origin is allowed only for administrative API credentials. Every such
    // route verifies Bearer authority or rejects Authorization (browser-only handlers).
    // It never relaxes the personal-cookie surface or accepts a mismatched Origin.
    let mut response = next.run(request).await;
    response.headers_mut().append(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("frame-ancestors 'none'"),
    );
    response
        .headers_mut()
        .insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}

fn static_ui(dir: &Path, base: &AdminBasePath) -> Router {
    const BASE_TAG: &str = "<base data-starmin-admin href=\"/\"";
    let file = dir.join("index.html");
    let base_tag = format!("<base data-starmin-admin href=\"{}\"", base.path("/"));
    let index = get(move || async move {
        let html = tokio::fs::read_to_string(file)
            .await
            .map_err(|_| AppError::NotFound("admin SPA"))?;
        if !html.contains(BASE_TAG) {
            return Err(AppError::internal("Admin SPA base tag is missing"));
        }
        Ok((
            [(CACHE_CONTROL, "no-cache")],
            Html(html.replacen(BASE_TAG, &base_tag, 1)),
        ))
    });
    Router::new()
        .route("/", index.clone())
        .route("/index.html", index.clone())
        .route_service("/favicon.svg", ServeFile::new(dir.join("favicon.svg")))
        // A deleted bundle must be a 404, never an HTML response to a module request.
        .nest_service("/assets", ServeDir::new(dir.join("assets")))
        .fallback_service(index)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use axum::body::{Body, to_bytes};
    use axum::http::{Method, Request, StatusCode};
    use tower::ServiceExt as _;

    use super::*;

    const INDEX: &str = r#"<!doctype html><base data-starmin-admin href="/"><script src="./assets/app-current.js"></script>"#;
    const BUNDLE: &str = "export const revision = 'current';";
    const FAVICON: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>";
    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "starmin-static-{}-{}",
                std::process::id(),
                NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&dir).unwrap();
            std::fs::create_dir(dir.join("assets")).unwrap();
            std::fs::write(dir.join("index.html"), INDEX).unwrap();
            std::fs::write(dir.join("assets/app-current.js"), BUNDLE).unwrap();
            std::fs::write(dir.join("favicon.svg"), FAVICON).unwrap();
            std::fs::write(dir.join("password"), "test-password").unwrap();
            Self(dir)
        }

        fn app(&self, with_ui: bool) -> Router {
            self.mounted_app(with_ui, "/")
        }

        fn mounted_app(&self, with_ui: bool, base: &str) -> Router {
            self.mounted_app_on(with_ui, base, "http://localhost:8080")
        }

        fn mounted_app_on(&self, with_ui: bool, base: &str, origin: &str) -> Router {
            let mut settings: Settings = config::Config::builder()
                .add_source(config::File::from_str(
                    include_str!("../config/default.toml"),
                    config::FileFormat::Toml,
                ))
                .build()
                .unwrap()
                .try_deserialize()
                .unwrap();
            settings.server.admin.static_dir = with_ui.then(|| self.0.clone());
            settings.server.admin_base_path = AdminBasePath::try_from(base.to_owned()).unwrap();
            settings.server.admin.public_origin = origin.parse().unwrap();
            settings.stalwart.password_file = self.0.join("password");
            let state = Arc::new(AdminState {
                stalwart: Stalwart::new(&settings.stalwart).unwrap(),
                db: PgPoolOptions::new().connect_lazy_with(PgConnectOptions::new()),
                directory: Directory::default(),
                metrics: Arc::new(
                    Metrics::new(
                        &settings.stalwart.metrics,
                        &settings.stalwart,
                        Stalwart::new(&settings.stalwart).unwrap(),
                    )
                    .unwrap(),
                ),
                local_admin: None,
                sso: None,
                login_limiter: LoginLimiter::default(),
                settings,
            });
            router(state)
        }

        async fn request(&self, method: Method, path: &str) -> axum::response::Response {
            static_ui(&self.0, &AdminBasePath::default())
                .oneshot(
                    Request::builder()
                        .header(HOST, "localhost:8080")
                        .header(ORIGIN, "http://localhost:8080")
                        .method(method)
                        .uri(path)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[tokio::test]
    async fn html_entry_points_require_revalidation() {
        let fixture = Fixture::new();
        for path in ["/", "/index.html", "/queue", "/mailboxes/abc", "/lists/abc"] {
            let response = fixture.request(Method::GET, path).await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(response.headers()[CACHE_CONTROL], "no-cache", "{path}");
            assert_eq!(
                to_bytes(response.into_body(), 1024).await.unwrap(),
                INDEX,
                "{path}"
            );
        }
        let response = fixture.request(Method::HEAD, "/queue").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[CACHE_CONTROL], "no-cache");
        assert!(
            to_bytes(response.into_body(), 1024)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn missing_assets_do_not_fall_back_to_html() {
        let fixture = Fixture::new();
        for path in [
            "/assets/missing.js",
            "/assets/missing.css",
            "/assets/missing.txt",
        ] {
            let response = fixture.request(Method::GET, path).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert_ne!(
                to_bytes(response.into_body(), 1024).await.unwrap(),
                INDEX,
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn current_assets_are_served_as_javascript() {
        let fixture = Fixture::new();
        let response = fixture.request(Method::GET, "/assets/app-current.js").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            response.headers()[axum::http::header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .contains("javascript")
        );
        assert_eq!(to_bytes(response.into_body(), 1024).await.unwrap(), BUNDLE);
    }

    #[tokio::test]
    async fn unknown_api_routes_are_json_with_or_without_the_ui() {
        let fixture = Fixture::new();
        for with_ui in [true, false] {
            let app = fixture.app(with_ui);
            for path in [
                "/api",
                "/api/",
                "/api/v1",
                "/api/v1/",
                "/api/v1/missing",
                "/api/v1/accounts/abc/sieve",
                "/api/v2/missing",
            ] {
                for method in [Method::GET, Method::POST, Method::HEAD] {
                    let response = app
                        .clone()
                        .oneshot(
                            Request::builder()
                                .header(HOST, "localhost:8080")
                                .header(ORIGIN, "http://localhost:8080")
                                .method(method.clone())
                                .uri(path)
                                .body(Body::empty())
                                .unwrap(),
                        )
                        .await
                        .unwrap();
                    assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
                    assert_eq!(
                        response.headers()[axum::http::header::CONTENT_TYPE],
                        "application/json"
                    );
                    let body = to_bytes(response.into_body(), 1024).await.unwrap();
                    if method == Method::HEAD {
                        assert!(body.is_empty());
                    } else {
                        let error: serde_json::Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(
                            error,
                            serde_json::json!({
                                "code": "not_found", "message": "API route not found"
                            })
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn the_api_namespace_preserves_known_routes_and_similarly_named_ui_routes() {
        let fixture = Fixture::new();
        let app = fixture.app(true);
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .header(HOST, "localhost:8080")
                    .header(ORIGIN, "http://localhost:8080")
                    .uri("/api/v1/auth/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[axum::http::header::CONTENT_TYPE],
            "application/json"
        );
        for path in ["/apiary", "/apiculture", "/api-v1", "/queue"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .header(HOST, "localhost:8080")
                        .header(ORIGIN, "http://localhost:8080")
                        .uri(path)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(response.headers()[CACHE_CONTROL], "no-cache", "{path}");
            assert_eq!(
                to_bytes(response.into_body(), 1024).await.unwrap(),
                INDEX,
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn admin_can_only_be_reached_at_the_configured_mount() {
        let fixture = Fixture::new();
        let app = fixture.mounted_app(true, "/admin");
        let request = |path: &str, host: &str, origin: Option<&str>, method: Method| {
            let mut request = Request::builder()
                .header(HOST, host)
                .uri(path)
                .method(method);
            if let Some(origin) = origin {
                request = request.header(ORIGIN, origin);
            }
            app.clone().oneshot(request.body(Body::empty()).unwrap())
        };
        let host = "localhost:8080";
        for path in [
            "/",
            "/api/v1/auth/config",
            "/assets/app-current.js",
            "/admin-extra/",
        ] {
            let response = request(path, host, None, Method::GET).await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
        let entry = request("/admin?one=1", host, None, Method::GET)
            .await
            .unwrap();
        assert_eq!(entry.status(), StatusCode::PERMANENT_REDIRECT);
        assert_eq!(
            entry.headers()[axum::http::header::LOCATION],
            "/admin/?one=1"
        );
        let page = request("/admin/mailboxes/example", host, None, Method::GET)
            .await
            .unwrap();
        assert_eq!(page.status(), StatusCode::OK);
        let html = to_bytes(page.into_body(), 1024).await.unwrap();
        assert!(
            std::str::from_utf8(&html)
                .unwrap()
                .contains(r#"<base data-starmin-admin href="/admin/">"#)
        );

        for (path, status) in [
            ("/admin/assets/app-current.js", StatusCode::OK),
            ("/admin/assets/missing.js", StatusCode::NOT_FOUND),
            ("/admin/api/v1/auth/config", StatusCode::OK),
            ("/admin/api/v1/nonexistent", StatusCode::NOT_FOUND),
            ("/admin/api/v1/docs/", StatusCode::OK),
        ] {
            assert_eq!(
                request(path, host, None, Method::GET)
                    .await
                    .unwrap()
                    .status(),
                status,
                "{path}"
            );
        }
        let docs = request("/admin/api/v1/docs", host, None, Method::GET)
            .await
            .unwrap();
        assert_eq!(
            docs.headers()[axum::http::header::LOCATION],
            "/admin/api/v1/docs/"
        );
        let spec = request("/admin/api/v1/openapi.json", host, None, Method::GET)
            .await
            .unwrap();
        let spec: serde_json::Value =
            serde_json::from_slice(&to_bytes(spec.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(spec["servers"][0]["url"], "/admin");
        for (host, origin) in [
            ("account.example.org", None),
            (host, Some("https://account.example.org")),
        ] {
            let response = request("/admin/api/v1/auth/config", host, origin, Method::GET)
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
        let mutation = request("/admin/api/v1/auth/logout", host, None, Method::POST)
            .await
            .unwrap();
        assert_eq!(mutation.status(), StatusCode::FORBIDDEN);
        let user = user_fixture(&fixture.0);
        let response = user
            .oneshot(
                Request::builder()
                    .header(HOST, "localhost:8081")
                    .uri("/admin/")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    fn user_fixture(dir: &Path) -> Router {
        user_fixture_on(dir, "http://localhost:8081")
    }

    fn user_fixture_on(dir: &Path, origin: &str) -> Router {
        let settings: Settings = config::Config::builder()
            .add_source(config::File::from_str(
                include_str!("../config/default.toml"),
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        let mut server = settings.server.user;
        server.static_dir = Some(dir.to_owned());
        server.public_origin = origin.parse().unwrap();
        let state = UserState::new(
            UserSettings {
                server,
                upstream: settings.user.upstream,
                auth: None,
                rules: settings.rules,
            },
            PgPoolOptions::new().connect_lazy_with(PgConnectOptions::new()),
        )
        .unwrap();
        user_router(Arc::new(state))
    }

    #[tokio::test]
    async fn a_shared_origin_still_uses_separate_routers_and_cookie_names() {
        use axum::http::header::COOKIE;

        const ORIGIN_URL: &str = "https://mail.example.com";
        let admin_root = Fixture::new();
        let personal_root = Fixture::new();
        std::fs::write(personal_root.0.join("index.html"), "Personal webmail").unwrap();
        let admin = admin_root.mounted_app_on(true, "/starmin", ORIGIN_URL);
        let personal = user_fixture_on(&personal_root.0, ORIGIN_URL);

        for (router, path, cookie, status) in [
            (&admin, "/", "", StatusCode::NOT_FOUND),
            (&admin, "/starmin/", "", StatusCode::OK),
            (
                &admin,
                "/starmin/api/v1/auth/me",
                "__Host-starmin_mail_session=personal",
                StatusCode::UNAUTHORIZED,
            ),
            (&personal, "/", "", StatusCode::OK),
            (&personal, "/starmin/", "", StatusCode::NOT_FOUND),
            (
                &personal,
                "/api/v1/admin/domains",
                "__Host-starmin_session=operator",
                StatusCode::NOT_FOUND,
            ),
            (
                &personal,
                "/api/v1/auth/me",
                "__Host-starmin_session=operator",
                StatusCode::UNAUTHORIZED,
            ),
            (&personal, "/login", "", StatusCode::NOT_FOUND),
            (&personal, "/jmap/session", "", StatusCode::NOT_FOUND),
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .header(HOST, "mail.example.com")
                        .header(ORIGIN, ORIGIN_URL)
                        .header(COOKIE, cookie)
                        .uri(path)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{path}");
            assert_eq!(
                response.headers()[CONTENT_SECURITY_POLICY],
                "frame-ancestors 'none'"
            );
            assert_eq!(response.headers()[X_CONTENT_TYPE_OPTIONS], "nosniff");
            if status == StatusCode::OK {
                let body = to_bytes(response.into_body(), 1024).await.unwrap();
                if path == "/" {
                    assert_eq!(body, "Personal webmail");
                } else {
                    assert!(
                        std::str::from_utf8(&body)
                            .unwrap()
                            .contains(r#"href="/starmin/""#)
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn personal_port_denies_every_administrative_section() {
        let fixture = Fixture::new();
        let app = user_fixture(&fixture.0);
        // Enumerate the owning admin schema rather than maintain a second path inventory.
        let document = serde_json::to_value(routes::openapi()).unwrap();
        for path in document["paths"].as_object().unwrap().keys() {
            if path == "/api/v1/health" || path.starts_with("/api/v1/auth/") {
                continue;
            }
            // The public brand document is deliberately shared with the personal listener as a
            // read-only route; its own test covers the reads. Every other administrative section
            // must not exist there, and the shared route must refuse every mutating method.
            if path == "/api/v1/branding" || path == "/api/v1/branding/favicon" {
                continue;
            }
            let path = path
                .replace("{id}", "foreign")
                .replace("{message_id}", "foreign")
                .replace("{blob_id}", "foreign")
                .replace("{kind}", "spam");
            for method in [
                Method::GET,
                Method::POST,
                Method::PUT,
                Method::PATCH,
                Method::DELETE,
            ] {
                let response = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .method(method)
                            .uri(&path)
                            .header(HOST, "localhost:8081")
                            .header(ORIGIN, "http://localhost:8081")
                            .header(
                                axum::http::header::COOKIE,
                                "__Host-starmin_session=transplanted",
                            )
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            }
        }
        for path in ["/api/v1/branding", "/api/v1/branding/favicon"] {
            for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
                let response = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .method(method.clone())
                            .uri(path)
                            .header(HOST, "localhost:8081")
                            .header(ORIGIN, "http://localhost:8081")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    response.status(),
                    StatusCode::METHOD_NOT_ALLOWED,
                    "{method} {path}"
                );
            }
        }
    }

    #[tokio::test]
    async fn only_admin_delegation_may_omit_the_browser_origin() {
        let fixture = Fixture::new();
        let admin = fixture.app(false);
        for path in ["/api/v1/mcp", "/api/v1/accounts", "/api/v1/auth/logout"] {
            let response = admin
                .clone()
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri(path)
                        .header(HOST, "localhost:8080")
                        .header(axum::http::header::AUTHORIZATION, "Bearer malformed")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            // The actual credential verifier (or browser-only rejection) must run;
            // a header is never itself sufficient to authenticate an operation.
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
        let response = admin
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/auth/logout")
                    .header(HOST, "localhost:8080")
                    .header(
                        axum::http::header::COOKIE,
                        "__Host-starmin_session=transplanted",
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let response = user_fixture(&fixture.0)
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/v1/preferences")
                    .header(HOST, "localhost:8081")
                    .header(axum::http::header::AUTHORIZATION, "Bearer malformed")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn delegated_requests_cannot_bypass_origin_or_host_validation() {
        let fixture = Fixture::new();
        let app = fixture.app(false);
        for (host, origins) in [
            ("localhost:8081", vec![]),
            ("localhost:8080", vec!["https://foreign.example.com"]),
            (
                "localhost:8080",
                vec!["http://localhost:8080", "https://foreign.example.com"],
            ),
        ] {
            let mut request = Request::builder()
                .method(Method::POST)
                .uri("/api/v1/mcp")
                .header(HOST, host)
                .header(axum::http::header::AUTHORIZATION, "Bearer malformed");
            for origin in origins {
                request = request.header(ORIGIN, origin);
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
    }

    #[tokio::test]
    async fn user_spa_has_no_admin_or_native_oauth_fallback() {
        let fixture = Fixture::new();
        let app = user_fixture(&fixture.0);
        for path in [
            "/mailboxes",
            "/queue",
            "/access",
            "/tokens",
            "/api/v1/openapi.json",
            "/api/v1/docs",
            "/api/v1/docs/",
            "/api/v1/docs/swagger-ui.css",
            "/audit",
            "/branding",
            "/spam",
            "/login",
            "/auth/token",
            "/.well-known/openid-configuration",
            "/jmap/",
            "/dav/",
            "/account/",
            "/assets/admin-missing.js",
            "/robots.txt",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header(HOST, "localhost:8081")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert_ne!(
                to_bytes(response.into_body(), 1024).await.unwrap(),
                INDEX,
                "{path}"
            );
        }
        for path in [
            "/",
            "/sign-in",
            "/mail",
            "/contacts",
            "/calendar",
            "/favicon.svg",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header(HOST, "localhost:8081")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }
    }

    #[tokio::test]
    async fn personal_origin_and_transplanted_cookie_fail_closed() {
        let fixture = Fixture::new();
        let app = user_fixture(&fixture.0);
        for (host, origin) in [
            ("localhost:8080", "http://localhost:8081"),
            ("localhost:8081", "http://localhost:8080"),
            ("other.example.com", "http://localhost:8081"),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/auth/config")
                        .header(HOST, host)
                        .header(ORIGIN, origin)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/auth/me")
                    .header(HOST, "localhost:8081")
                    .header(
                        axum::http::header::COOKIE,
                        "__Host-starmin_session=transplanted",
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
}
