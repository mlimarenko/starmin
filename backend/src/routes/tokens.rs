//! Owner-bound, cookie-only management of scoped API credentials.

use std::sync::Arc;

use axum::extract::{Path, State, rejection::JsonRejection};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, Operator, Role, lock_user_grants, random_token, token_hash};
use crate::error::{AppError, AppResult};

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/tokens", get(token_list).post(token_create))
        .route("/tokens/{id}/revoke", post(token_revoke))
}

#[derive(OpenApi)]
#[openapi(
    paths(token_list, token_create, token_revoke),
    components(schemas(
        ApiToken,
        TokenList,
        CreateToken,
        CreatedToken,
        Capability,
        TokenCapability
    ))
)]
pub(crate) struct Api;

#[derive(Serialize, ToSchema)]
pub(crate) struct ApiToken {
    id: i64,
    name: String,
    capabilities: Vec<Capability>,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct TokenCapability {
    id: Capability,
    available: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct TokenList {
    items: Vec<ApiToken>,
    capabilities: Vec<TokenCapability>,
    api_url: String,
    openapi_url: String,
    swagger_url: String,
    mcp_url: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateToken {
    name: String,
    capabilities: Vec<Capability>,
    expires_at: DateTime<Utc>,
}

// Deliberately no Debug: the creation response contains a one-time credential.
#[derive(Serialize, ToSchema)]
pub(crate) struct CreatedToken {
    item: ApiToken,
    secret: String,
}

#[derive(sqlx::FromRow)]
struct TokenRow {
    id: i64,
    name: String,
    capabilities: sqlx::types::Json<Vec<Capability>>,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
}

impl From<TokenRow> for ApiToken {
    fn from(row: TokenRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            capabilities: row.capabilities.0,
            created_at: row.created_at,
            expires_at: row.expires_at,
            revoked_at: row.revoked_at,
        }
    }
}

fn cookie_only(op: &Operator) -> AppResult<()> {
    if op.delegation.is_some() {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

#[utoipa::path(get, path = "/api/v1/tokens", tag = "tokens", operation_id = "token_list", responses((status = 200, body = TokenList), (status = 401)))]
async fn token_list(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<TokenList>> {
    cookie_only(&op)?;
    let api_url = format!(
        "{}{}",
        state
            .settings
            .server
            .admin
            .public_origin
            .as_str()
            .trim_end_matches('/'),
        state.settings.server.admin_base_path.path("/api/v1"),
    );
    let rows: Vec<TokenRow> = sqlx::query_as("SELECT id, name, capabilities, created_at, expires_at, revoked_at FROM api_tokens WHERE owner_id = $1 ORDER BY id DESC")
        .bind(op.user_id).fetch_all(&state.db).await?;
    Ok(Json(TokenList {
        items: rows.into_iter().map(Into::into).collect(),
        capabilities: Capability::all()
            .into_iter()
            .map(|id| TokenCapability {
                id,
                available: op.can(id),
            })
            .collect(),
        openapi_url: format!("{api_url}/openapi.json"),
        swagger_url: format!("{api_url}/docs/"),
        mcp_url: format!("{api_url}/mcp"),
        api_url,
    }))
}

fn validate(change: &mut CreateToken, now: DateTime<Utc>) -> AppResult<()> {
    change.name = change.name.trim().to_owned();
    let count = change.name.chars().count();
    let unique: std::collections::HashSet<_> = change.capabilities.iter().collect();
    if !(1..=80).contains(&count)
        || change.capabilities.is_empty()
        || unique.len() != change.capabilities.len()
        || change.expires_at <= now
        || change.expires_at > now + Duration::days(365)
    {
        return Err(AppError::invalid(
            "tokens.invalid",
            "name, capabilities or expiration are invalid",
        ));
    }
    Ok(())
}

#[utoipa::path(post, path = "/api/v1/tokens", tag = "tokens", operation_id = "token_create", request_body = CreateToken, responses((status = 201, body = CreatedToken), (status = 400), (status = 403)))]
async fn token_create(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: Result<Json<CreateToken>, JsonRejection>,
) -> AppResult<(StatusCode, Json<CreatedToken>)> {
    cookie_only(&op)?;
    let mut change = body
        .map_err(|_| AppError::invalid("tokens.invalid", "invalid token request"))?
        .0;
    validate(&mut change, Utc::now())?;
    let created = audit::run(&state.db, &op, "tokens.create", "tokens", json!({"name": change.name, "capabilities": change.capabilities, "expires_at": change.expires_at}), async {
        let mut tx = state.db.begin().await?;
        lock_user_grants(&mut tx).await?;
        let current: Option<(String, bool)> = sqlx::query_as("SELECT role, disabled FROM users WHERE id = $1")
            .bind(op.user_id).fetch_optional(&mut *tx).await?;
        let role = current.filter(|(_, disabled)| !disabled).and_then(|(role, _)| Role::parse(&role)).ok_or(AppError::Unauthorized)?;
        if change.capabilities.iter().any(|cap| !role.allows(*cap)) {
            return Err(AppError::TokenScopeDenied);
        }
        validate(&mut change, Utc::now())?;
        let active: i64 = sqlx::query_scalar("SELECT count(*) FROM api_tokens WHERE owner_id = $1 AND revoked_at IS NULL AND expires_at > now()")
            .bind(op.user_id).fetch_one(&mut *tx).await?;
        if active >= 100 {
            return Err(AppError::invalid("tokens.limit", "at most 100 active tokens are allowed"));
        }
        let secret = format!("starmin_api_{}", random_token());
        let row: TokenRow = sqlx::query_as("INSERT INTO api_tokens (owner_id, token_hash, name, capabilities, expires_at) VALUES ($1, $2, $3, $4, $5) RETURNING id, name, capabilities, created_at, expires_at, revoked_at")
            .bind(op.user_id).bind(token_hash(&secret)).bind(&change.name).bind(sqlx::types::Json(&change.capabilities)).bind(change.expires_at).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(CreatedToken { item: row.into(), secret })
    }).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(post, path = "/api/v1/tokens/{id}/revoke", tag = "tokens", operation_id = "token_revoke", params(("id" = i64, Path)), responses((status = 200, body = ApiToken), (status = 404)))]
async fn token_revoke(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<i64>,
) -> AppResult<Json<ApiToken>> {
    cookie_only(&op)?;
    let item = audit::run(&state.db, &op, "tokens.revoke", &id.to_string(), json!({}), async {
        let row: TokenRow = sqlx::query_as("UPDATE api_tokens SET revoked_at = coalesce(revoked_at, now()) WHERE id = $1 AND owner_id = $2 RETURNING id, name, capabilities, created_at, expires_at, revoked_at")
            .bind(id).bind(op.user_id).fetch_optional(&state.db).await?.ok_or(AppError::NotFound("token"))?;
        Ok(row.into())
    }).await?;
    Ok(Json(item))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::{Method, Request};
    use axum_extra::extract::cookie::CookieJar;
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use tower::ServiceExt as _;

    async fn database() -> Option<sqlx::PgPool> {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("STARMIN_TEST_REQUIRE_DB").is_err(),
                "DATABASE_URL is required"
            );
            return None;
        };
        let options: PgConnectOptions = url.parse().unwrap();
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options.clone())
            .await
            .unwrap();
        let suffix: String = random_token()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let schema = format!("tokens_{suffix}").to_lowercase();
        // Schema is generated from a fixed prefix and ASCII alphanumerics.
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&admin)
            .await
            .unwrap();
        admin.close().await;
        let db = PgPoolOptions::new()
            .max_connections(5)
            .after_connect(move |connection, _| {
                let sql = format!("SET search_path TO {schema}");
                Box::pin(async move {
                    // search_path contains only the generated ASCII-alphanumeric schema.
                    sqlx::query(sqlx::AssertSqlSafe(sql))
                        .execute(connection)
                        .await?;
                    Ok(())
                })
            })
            .connect_with(options)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        Some(db)
    }

    fn state(db: sqlx::PgPool) -> Arc<AdminState> {
        let mut settings: crate::config::Settings = config::Config::builder()
            .add_source(config::File::from_str(
                include_str!("../../config/default.toml"),
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        settings.stalwart.password_file = "/dev/null".into();
        settings.server.admin.static_dir = None;
        settings.server.admin.public_origin = "https://example.com".parse().unwrap();
        let stalwart = crate::stalwart::Stalwart::new(&settings.stalwart).unwrap();
        Arc::new(AdminState {
            metrics: Arc::new(
                crate::metrics::Metrics::new(
                    &settings.stalwart.metrics,
                    &settings.stalwart,
                    stalwart.clone(),
                )
                .unwrap(),
            ),
            stalwart,
            directory: crate::directory::Directory::default(),
            settings,
            db,
            local_admin: None,
            sso: None,
            login_limiter: crate::auth::local::LoginLimiter::default(),
        })
    }

    async fn owner(state: &AdminState, subject: &str, role: Role) -> (i64, String, String) {
        let id: i64 = sqlx::query_scalar("INSERT INTO users (issuer, subject, login, display_name, role) VALUES ('https://example.com', $1, $1, $1, $2) RETURNING id")
            .bind(subject).bind(role.as_str()).fetch_one(&state.db).await.unwrap();
        let jar = crate::auth::start_session(state, CookieJar::new(), id)
            .await
            .unwrap();
        let cookie = format!(
            "{}={}",
            crate::auth::SESSION_COOKIE,
            jar.get(crate::auth::SESSION_COOKIE).unwrap().value()
        );
        let csrf: String = sqlx::query_scalar("SELECT csrf_token FROM sessions WHERE user_id = $1")
            .bind(id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        (id, cookie, csrf)
    }

    async fn wire(
        state: &Arc<AdminState>,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "example.com");
        if !headers.iter().any(|(key, _)| *key == "authorization")
            && !headers.iter().any(|(key, _)| *key == "origin")
        {
            request = request.header("origin", "https://example.com");
        }
        for (key, value) in headers {
            request = request.header(*key, *value);
        }
        let response = crate::app::router(state.clone())
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    async fn mint(
        state: &Arc<AdminState>,
        cookie: &str,
        csrf: &str,
        capabilities: Vec<Capability>,
    ) -> (StatusCode, serde_json::Value) {
        wire(state, Method::POST, "/api/v1/tokens", &[("cookie",cookie),("x-csrf-token",csrf),("content-type","application/json")], json!({"name":"Example", "capabilities":capabilities,"expires_at":Utc::now() + Duration::days(1)})).await
    }

    async fn rpc(
        state: &Arc<AdminState>,
        secret: &str,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let bearer = format!("Bearer {secret}");
        wire(
            state,
            Method::POST,
            "/api/v1/mcp",
            &[
                ("authorization", &bearer),
                ("content-type", "application/json"),
                ("accept", "application/json, text/event-stream"),
                ("mcp-protocol-version", "2025-11-25"),
            ],
            body,
        )
        .await
    }

    #[tokio::test]
    async fn rest_scopes_and_role_catalogue() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (_, cookie, csrf) = owner(&state, "api-owner", Role::Admin).await;
        let (target, _, _) = owner(&state, "sso-member", Role::Observer).await;
        let (_, created) = mint(&state, &cookie, &csrf, vec![Capability::ManageUsers]).await;
        let bearer = format!("Bearer {}", created["secret"].as_str().unwrap());
        let (status, catalogue) = wire(
            &state,
            Method::GET,
            "/api/v1/users",
            &[("authorization", &bearer)],
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        for definition in catalogue["roles"].as_array().unwrap() {
            let role: Role = serde_json::from_value(definition["role"].clone()).unwrap();
            assert_eq!(
                definition["capabilities"],
                serde_json::to_value(role.capabilities()).unwrap()
            );
        }
        assert_eq!(
            wire(
                &state,
                Method::GET,
                "/api/v1/audit",
                &[("authorization", &bearer)],
                json!(null)
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        let (status, updated) = wire(
            &state,
            Method::PATCH,
            &format!("/api/v1/users/{target}"),
            &[
                ("authorization", &bearer),
                ("content-type", "application/json"),
            ],
            json!({"role":"operator", "disabled":false}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["role"], "operator");
    }

    #[tokio::test]
    async fn server_capabilities_deny_every_non_admin_role() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        for role in [
            Role::Observer,
            Role::Operator,
            Role::MailSupport,
            Role::ServerAdmin,
        ] {
            let (_, cookie, csrf) = owner(&state, role.as_str(), role).await;
            for (method, path, body) in [
                (Method::GET, "/api/v1/server/settings", json!(null)),
                (Method::GET, "/api/v1/server/logs", json!(null)),
                (Method::GET, "/api/v1/server/blocked-ips", json!(null)),
                (
                    Method::POST,
                    "/api/v1/server/blocked-ips/b/unblock",
                    json!({}),
                ),
                (
                    Method::PATCH,
                    "/api/v1/server/settings",
                    json!({"section":"http","changes":{"rateLimitAnonymous":null}}),
                ),
                (
                    Method::POST,
                    "/api/v1/server/actions",
                    json!({"action":"reload-settings","confirm":true}),
                ),
                (
                    Method::POST,
                    "/api/v1/server/diagnostics",
                    json!({"fixture":"spam-basic","confirm":true}),
                ),
            ] {
                assert_eq!(
                    wire(
                        &state,
                        method,
                        path,
                        &[
                            ("cookie", &cookie),
                            ("x-csrf-token", &csrf),
                            ("content-type", "application/json")
                        ],
                        body
                    )
                    .await
                    .0,
                    StatusCode::FORBIDDEN
                );
            }
            for capability in [
                Capability::ViewServer,
                Capability::ManageServer,
                Capability::RunServerActions,
                Capability::RunDiagnostics,
            ] {
                assert_eq!(
                    mint(&state, &cookie, &csrf, vec![capability]).await.0,
                    StatusCode::FORBIDDEN
                );
            }
        }
    }

    #[tokio::test]
    async fn server_capabilities_require_current_admin_and_explicit_token_scopes() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (admin, cookie, csrf) = owner(&state, "admin", Role::Admin).await;
        for path in [
            "/api/v1/server/actions",
            "/api/v1/server/diagnostics",
            "/api/v1/server/blocked-ips/b/unblock",
        ] {
            assert_eq!(
                wire(
                    &state,
                    Method::POST,
                    path,
                    &[("cookie", &cookie), ("content-type", "application/json")],
                    json!({"confirm":true})
                )
                .await
                .0,
                StatusCode::FORBIDDEN
            );
        }
        for scopes in [
            vec![Capability::ViewServer],
            vec![Capability::ManageServer],
            vec![Capability::RunServerActions],
            vec![Capability::ManageServer, Capability::RunServerActions],
        ] {
            let allowed = scopes.len() == 2;
            let (_, token) = mint(&state, &cookie, &csrf, scopes).await;
            let bearer = format!("Bearer {}", token["secret"].as_str().unwrap());
            assert_eq!(
                wire(
                    &state,
                    Method::POST,
                    "/api/v1/server/blocked-ips/b/unblock",
                    &[
                        ("authorization", &bearer),
                        ("content-type", "application/json")
                    ],
                    json!({})
                )
                .await
                .0,
                if allowed {
                    StatusCode::BAD_REQUEST
                } else {
                    StatusCode::FORBIDDEN
                }
            );
        }
        let (_, old) = mint(&state, &cookie, &csrf, vec![Capability::ManageSpam]).await;
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"server_settings","arguments":{}}});
        let (_, denied) = rpc(&state, old["secret"].as_str().unwrap(), call.clone()).await;
        assert_eq!(denied["result"]["structuredContent"]["status"], 403);
        let (_, scoped) = mint(&state, &cookie, &csrf, vec![Capability::ViewServer]).await;
        let bearer = format!("Bearer {}", scoped["secret"].as_str().unwrap());
        assert_eq!(
            wire(
                &state,
                Method::POST,
                "/api/v1/server/actions",
                &[
                    ("authorization", &bearer),
                    ("content-type", "application/json")
                ],
                json!({"action":"reload-settings","confirm":true})
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        sqlx::query("UPDATE users SET role='server-admin' WHERE id=$1")
            .bind(admin)
            .execute(&state.db)
            .await
            .unwrap();
        let (_, denied) = rpc(&state, scoped["secret"].as_str().unwrap(), call).await;
        assert_eq!(denied["result"]["structuredContent"]["status"], 403);
    }

    struct ServerFixture {
        calls: std::sync::Mutex<Vec<serde_json::Value>>,
        acknowledgement: serde_json::Value,
        readback: serde_json::Value,
    }

    async fn server_fixture_reply(
        axum::extract::State(fixture): axum::extract::State<Arc<ServerFixture>>,
        Json(request): Json<serde_json::Value>,
    ) -> Json<serde_json::Value> {
        let responses: Vec<_> = request["methodCalls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|call| {
                fixture.calls.lock().unwrap().push(call.clone());
                let result = if call[0] == "x:BlockedIp/get" {
                    let field = if fixture.calls.lock().unwrap().len() == 1 {
                        "before"
                    } else {
                        "after"
                    };
                    fixture.readback[field].clone()
                } else if call[0] == "x:Action/set" && fixture.readback.get("reload").is_some() {
                    fixture.readback["reload"].clone()
                } else if call[0] == "x:Http/set"
                    || call[0] == "x:BlockedIp/set"
                    || call[0] == "x:Action/set"
                    || call[0] == "x:Log/query"
                    || call[0] == "x:MtaInboundSession/set"
                    || call[0] == "x:SystemSettings/set"
                {
                    fixture.acknowledgement.clone()
                } else if call[0] == "x:Log/get" {
                    fixture.readback.clone()
                } else if call[0] == "x:MtaInboundSession/get" || call[0] == "x:SystemSettings/get"
                {
                    let field = if fixture.calls.lock().unwrap().len() == 1 {
                        "before"
                    } else {
                        "after"
                    };
                    json!({"list":[fixture.readback[field].clone()]})
                } else {
                    assert_eq!(call[0], "x:Http/get");
                    json!({"list":[fixture.readback.clone()]})
                };
                if result.get("type").is_some() {
                    json!(["error", result, call[2]])
                } else {
                    json!([call[0], result, call[2]])
                }
            })
            .collect();
        Json(json!({"methodResponses":responses}))
    }

    async fn server_fixture_state(
        db: sqlx::PgPool,
        fixture: Arc<ServerFixture>,
    ) -> (Arc<AdminState>, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new()
            .route("/jmap/", axum::routing::post(server_fixture_reply))
            .with_state(fixture);
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let mut state = state(db);
        let mutable = Arc::get_mut(&mut state).unwrap();
        mutable.settings.stalwart.base_url = format!("http://{address}").parse().unwrap();
        mutable.stalwart = crate::stalwart::Stalwart::new(&mutable.settings.stalwart).unwrap();
        (state, task)
    }

    #[tokio::test]
    async fn server_save_requires_ack_and_matching_readback_without_retry() {
        for (acknowledgement, rate, expected, calls) in [
            (
                json!({"updated":{"singleton":null}}),
                json!(null),
                StatusCode::OK,
                2,
            ),
            (json!({}), json!(null), StatusCode::CONFLICT, 1),
            (
                json!({"notUpdated":{"singleton":{"type":"forbidden","description":"PRIVATE_SENTINEL"}}}),
                json!(null),
                StatusCode::CONFLICT,
                1,
            ),
            (
                json!({"updated":{"singleton":null}}),
                json!({"count":1,"period":1000}),
                StatusCode::CONFLICT,
                2,
            ),
        ] {
            let Some(db) = database().await else {
                return;
            };
            let fixture = Arc::new(ServerFixture {
                calls: std::sync::Mutex::new(Vec::new()),
                acknowledgement,
                readback: json!({"id":"singleton","rateLimitAnonymous":rate,"rateLimitAuthenticated":null,"unknown":"PRIVATE_SENTINEL"}),
            });
            let (state, task) = server_fixture_state(db, fixture.clone()).await;
            let (_, cookie, csrf) = owner(&state, "save-admin", Role::Admin).await;
            let (status, result) = wire(
                &state,
                Method::PATCH,
                "/api/v1/server/settings",
                &[
                    ("cookie", &cookie),
                    ("x-csrf-token", &csrf),
                    ("content-type", "application/json"),
                ],
                json!({"section":"http","changes":{"rateLimitAnonymous":null}}),
            )
            .await;
            assert_eq!(status, expected);
            assert!(!result.to_string().contains("PRIVATE_SENTINEL"));
            {
                let observed = fixture.calls.lock().unwrap();
                assert_eq!(observed.len(), calls);
                assert_eq!(
                    observed[0][1],
                    json!({"update":{"singleton":{"rateLimitAnonymous":null}}})
                );
            }
            let audited: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM audit_log WHERE actor=$1 AND action='server.settings.update'",
            )
            .bind("save-admin")
            .fetch_one(&state.db)
            .await
            .unwrap();
            assert_eq!(audited, 1);
            task.abort();
        }
    }

    #[tokio::test]
    async fn server_unblock_audits_native_snapshot_and_partial_outcomes() {
        for (reload, break_audit, expected) in [
            (
                json!({"created":{"operation":{"id":"b"}}}),
                false,
                StatusCode::OK,
            ),
            (
                json!({"notCreated":{"operation":{"type":"forbidden","description":"PRIVATE_SENTINEL"}}}),
                false,
                StatusCode::CONFLICT,
            ),
            (
                json!({"created":{"operation":{"id":"b"}}}),
                true,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
        ] {
            let Some(db) = database().await else {
                return;
            };
            let record = json!({"id":"b","address":"192.0.2.21","reason":"manual","createdAt":"2026-01-01T00:00:00Z","expiresAt":null});
            let fixture = Arc::new(ServerFixture {
                calls: std::sync::Mutex::new(Vec::new()),
                acknowledgement: json!({"destroyed":["b"]}),
                readback: json!({"before":{"list":[record],"notFound":[]},"after":{"list":[],"notFound":["b"]},"reload":reload}),
            });
            let (state, task) = server_fixture_state(db, fixture.clone()).await;
            let (_, cookie, csrf) = owner(&state, "unblock-admin", Role::Admin).await;
            if break_audit {
                sqlx::query("DROP TABLE audit_log")
                    .execute(&state.db)
                    .await
                    .unwrap();
            }
            let (status, result) = wire(&state, Method::POST, "/api/v1/server/blocked-ips/b/unblock", &[("cookie", &cookie), ("x-csrf-token", &csrf), ("content-type", "application/json")], json!({"confirm_address":"192.0.2.21","expected":{"id":"b","address":"192.0.2.21","reason":"manual","created_at":"2026-01-01T00:00:00Z","expires_at":null}})).await;
            assert_eq!(status, expected);
            assert!(!result.to_string().contains("PRIVATE_SENTINEL"));
            assert_eq!(fixture.calls.lock().unwrap().len(), 4);
            if !break_audit {
                let rows: Vec<(String, serde_json::Value)> = sqlx::query_as("SELECT outcome, details FROM audit_log WHERE action='server.blocked_ips.unblock' AND target='b'").fetch_all(&state.db).await.unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(
                    rows[0].0,
                    if expected == StatusCode::OK {
                        "ok"
                    } else {
                        "error"
                    }
                );
                assert_eq!(rows[0].1["expected"]["address"], "192.0.2.21");
                assert_eq!(rows[0].1["expected"]["reason"], "manual");
            }
            task.abort();
        }
    }

    #[tokio::test]
    async fn server_actions_confirm_acknowledge_and_audit_without_retry() {
        for (acknowledgement, expected) in [
            (
                json!({"created":{"operation":{"id":"fixture"}}}),
                StatusCode::OK,
            ),
            (
                json!({"notCreated":{"operation":{"type":"forbidden","description":"PRIVATE_SENTINEL"}}}),
                StatusCode::CONFLICT,
            ),
            (json!({}), StatusCode::BAD_GATEWAY),
            (json!({"created":{"operation":{}}}), StatusCode::BAD_GATEWAY),
        ] {
            let Some(db) = database().await else {
                return;
            };
            let fixture = Arc::new(ServerFixture {
                calls: std::sync::Mutex::new(Vec::new()),
                acknowledgement,
                readback: json!({}),
            });
            let (state, task) = server_fixture_state(db, fixture.clone()).await;
            let (_, cookie, csrf) = owner(&state, "action-admin", Role::Admin).await;
            for body in [
                json!({"action":"reload-settings","confirm":false}),
                json!({"action":"shell","confirm":true}),
                json!({"action":"reload-settings","confirm":true,"target":"PRIVATE_SENTINEL"}),
            ] {
                assert_eq!(
                    wire(
                        &state,
                        Method::POST,
                        "/api/v1/server/actions",
                        &[
                            ("cookie", &cookie),
                            ("x-csrf-token", &csrf),
                            ("content-type", "application/json")
                        ],
                        body
                    )
                    .await
                    .0,
                    StatusCode::BAD_REQUEST
                );
            }
            assert!(fixture.calls.lock().unwrap().is_empty());
            let (status, result) = wire(
                &state,
                Method::POST,
                "/api/v1/server/actions",
                &[
                    ("cookie", &cookie),
                    ("x-csrf-token", &csrf),
                    ("content-type", "application/json"),
                ],
                json!({"action":"reload-settings","confirm":true}),
            )
            .await;
            assert_eq!(status, expected);
            assert!(!result.to_string().contains("PRIVATE_SENTINEL"));
            assert_eq!(fixture.calls.lock().unwrap().len(), 1);
            let audited: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE actor='action-admin' AND action='server.actions.run'").fetch_one(&state.db).await.unwrap();
            assert_eq!(audited, 1);
            task.abort();
        }
    }

    #[tokio::test]
    async fn server_smtp_leaf_save_and_system_restart_pending_readback() {
        let smtp = json!({"id":"singleton","maxDuration":{"match":{},"else":"10m"},"idleTimeout":{"match":{"0":{"if":"PRIVATE_SENTINEL","then":"10m"}},"else":"5m","unknown":"PRIVATE_SENTINEL"},"transferLimit":{"match":{},"else":"1000000"}});
        let mut smtp_after = smtp.clone();
        smtp_after["idleTimeout"]["else"] = json!("900000");
        for (body, before, after, patch, activation) in [
            (
                json!({"section":"smtp-session","changes":{"idleTimeout":{"value":900_000}}}),
                smtp,
                smtp_after,
                json!({"idleTimeout/else":"900000"}),
                "pending_reload",
            ),
            (
                json!({"section":"system","changes":{"maxConnections":9000}}),
                json!({"id":"singleton","maxConnections":8192,"threadPoolSize":4,"unknown":"PRIVATE_SENTINEL"}),
                json!({"id":"singleton","maxConnections":9000,"threadPoolSize":4,"unknown":"PRIVATE_SENTINEL"}),
                json!({"maxConnections":9000}),
                "pending_restart",
            ),
        ] {
            let Some(db) = database().await else {
                return;
            };
            let fixture = Arc::new(ServerFixture {
                calls: std::sync::Mutex::new(Vec::new()),
                acknowledgement: json!({"updated":{"singleton":null}}),
                readback: json!({"before":before,"after":after}),
            });
            let (state, task) = server_fixture_state(db, fixture.clone()).await;
            let (_, cookie, csrf) = owner(&state, "numeric-admin", Role::Admin).await;
            let (status, result) = wire(
                &state,
                Method::PATCH,
                "/api/v1/server/settings",
                &[
                    ("cookie", &cookie),
                    ("x-csrf-token", &csrf),
                    ("content-type", "application/json"),
                ],
                body,
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(result["activation"], activation);
            assert!(!result.to_string().contains("PRIVATE_SENTINEL"));
            {
                let observed = fixture.calls.lock().unwrap();
                assert_eq!(observed.len(), 3);
                assert_eq!(observed[1][1], json!({"update":{"singleton":patch}}));
            }
            let audited: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE actor='numeric-admin' AND action='server.settings.update'").fetch_one(&state.db).await.unwrap();
            assert_eq!(audited, 1);
            task.abort();
        }
    }

    #[tokio::test]
    async fn server_diagnostics_fixed_inputs_confirmation_safe_projection_and_audit() {
        let Some(db) = database().await else {
            return;
        };
        let fixture = Arc::new(ServerFixture {
            calls: std::sync::Mutex::new(Vec::new()),
            acknowledgement: json!({"created":{"operation":{"score":0.5,"result":"ham","tags":{"PRIVATE_SENTINEL":{"score":0.5,"disposition":"score"}},"details":"PRIVATE_SENTINEL"}}}),
            readback: json!({}),
        });
        let (state, task) = server_fixture_state(db, fixture.clone()).await;
        let (_, cookie, csrf) = owner(&state, "diagnostic-admin", Role::Admin).await;
        for body in [
            json!({"fixture":"spam-basic","confirm":false}),
            json!({"fixture":"spam-basic","confirm":true,"message":"PRIVATE_SENTINEL"}),
            json!({"fixture":"arbitrary","confirm":true}),
            json!({"fixture":"spam-basic"}),
        ] {
            assert_eq!(
                wire(
                    &state,
                    Method::POST,
                    "/api/v1/server/diagnostics",
                    &[
                        ("cookie", &cookie),
                        ("x-csrf-token", &csrf),
                        ("content-type", "application/json")
                    ],
                    body
                )
                .await
                .0,
                StatusCode::BAD_REQUEST
            );
        }
        assert!(fixture.calls.lock().unwrap().is_empty());
        let (status, result) = wire(
            &state,
            Method::POST,
            "/api/v1/server/diagnostics",
            &[
                ("cookie", &cookie),
                ("x-csrf-token", &csrf),
                ("content-type", "application/json"),
            ],
            json!({"fixture":"spam-basic","confirm":true}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(result["tag_count"], 1);
        assert!(!result.to_string().contains("PRIVATE_SENTINEL"));
        assert_eq!(
            fixture.calls.lock().unwrap()[0][1]["create"]["operation"]["remoteIp"],
            "192.0.2.1"
        );
        let audited: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE actor='diagnostic-admin' AND action='server.diagnostics.run'").fetch_one(&state.db).await.unwrap();
        assert_eq!(audited, 1);
        task.abort();
    }

    fn native_log_responses() -> [(serde_json::Value, serde_json::Value, StatusCode); 7] {
        [
            (
                json!({"position":0,"ids":["b"]}),
                json!({"list":[{"id":"b","timestamp":"2026-01-01T00:00:00Z","level":"warn","event":"auth.failed","details":"accountName = \"user@example.com\", remoteIp = 192.0.2.1, reason = \"Invalid credentials\", contents = \"PRIVATE_SENTINEL\", causedBy = failure (auth.error) { details = \"OPAQUE_SENTINEL\" }"}],"notFound":[]}),
                StatusCode::OK,
            ),
            (
                json!({"position":0,"ids":["b"]}),
                json!({"list":[{"id":"b","timestamp":"2026-01-01T00:00:00Z","level":"info","event":"PRIVATE_SENTINEL","details":"PRIVATE_SENTINEL","spans":["PRIVATE_SENTINEL"]}],"notFound":[]}),
                StatusCode::OK,
            ),
            (json!({"position":0,"ids":[]}), json!({}), StatusCode::OK),
            (json!({}), json!({}), StatusCode::BAD_GATEWAY),
            (
                json!({"type":"invalidArguments","description":"No log tracers configured: PRIVATE_SENTINEL"}),
                json!({}),
                StatusCode::BAD_GATEWAY,
            ),
            (
                json!({"position":0,"ids":["b"]}),
                json!({"type":"invalidArguments","description":"Log tracer removed: PRIVATE_SENTINEL"}),
                StatusCode::BAD_GATEWAY,
            ),
            (
                json!({"position":0,"ids":["b"],"details":"x".repeat(256*1024)}),
                json!({}),
                StatusCode::BAD_GATEWAY,
            ),
        ]
    }

    #[tokio::test]
    async fn server_logs_bounds_details_empty_unavailable_and_audit() {
        for (query, native, expected) in native_log_responses() {
            let Some(db) = database().await else {
                return;
            };
            let fixture = Arc::new(ServerFixture {
                calls: std::sync::Mutex::new(Vec::new()),
                acknowledgement: query,
                readback: native,
            });
            let (state, task) = server_fixture_state(db, fixture.clone()).await;
            let (_, cookie, csrf) = owner(&state, "logs-admin", Role::Admin).await;
            for suffix in [
                "?limit=0",
                "?limit=101",
                "?cursor=../private",
                "?path=private",
                "?search=private",
            ] {
                assert_eq!(
                    wire(
                        &state,
                        Method::GET,
                        &format!("/api/v1/server/logs{suffix}"),
                        &[("cookie", &cookie)],
                        json!(null)
                    )
                    .await
                    .0,
                    StatusCode::BAD_REQUEST
                );
            }
            assert!(fixture.calls.lock().unwrap().is_empty());
            let (status, result) = wire(
                &state,
                Method::GET,
                "/api/v1/server/logs?limit=1",
                &[("cookie", &cookie)],
                json!(null),
            )
            .await;
            assert_eq!(status, expected);
            assert!(!result.to_string().contains("PRIVATE_SENTINEL"));
            assert!(!result.to_string().contains("OPAQUE_SENTINEL"));
            if status == StatusCode::OK {
                assert_eq!(result["available"], true);
                if result["entries"][0]["code"] == "auth.failed" {
                    assert_eq!(
                        result["entries"][0]["details"],
                        json!([
                            {"key":"accountName","value":"user@example.com"},
                            {"key":"remoteIp","value":"192.0.2.1"},
                            {"key":"reason","value":"Invalid credentials"},
                            {"key":"causedBy","value":"auth.error"},
                        ])
                    );
                    assert_eq!(result["entries"][0]["details_omitted"], true);
                }
            } else {
                assert_eq!(result["code"], "stalwart.unavailable");
            }
            let (_, scoped) = mint(&state, &cookie, &csrf, vec![Capability::ViewServer]).await;
            let (_, response) = rpc(
                &state,
                scoped["secret"].as_str().unwrap(),
                json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"server_logs","arguments":{"query":{"limit":1}}}}),
            ).await;
            assert_eq!(
                response["result"]["structuredContent"]["status"],
                expected.as_u16()
            );
            assert_eq!(response["result"]["structuredContent"]["body"], result);
            assert!(!response.to_string().contains("OPAQUE_SENTINEL"));
            let audited: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE actor='logs-admin' AND action='server.logs.read'").fetch_one(&state.db).await.unwrap();
            assert_eq!(audited, 2);
            task.abort();
        }
    }

    #[tokio::test]
    async fn server_logs_filters_native_query_before_paging_and_fails_closed() {
        let Some(db) = database().await else {
            return;
        };
        let fixture = Arc::new(ServerFixture {
            calls: std::sync::Mutex::new(Vec::new()),
            acknowledgement: json!({"position":0,"ids":["b"]}),
            readback: json!({"list":[{"id":"b","timestamp":"2026-01-01T00:00:00Z","level":"info","event":"message-ingest.spam","details":"queueId = 7"}],"notFound":[]}),
        });
        let (state, task) = server_fixture_state(db.clone(), fixture.clone()).await;
        let (_, cookie, _) = owner(&state, "logs-filter-admin", Role::Admin).await;
        let (status, result) = wire(
            &state,
            Method::GET,
            "/api/v1/server/logs?limit=1&event=message-ingest-spam",
            &[("cookie", &cookie)],
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(result["entries"][0]["code"], "message-ingest.spam");
        {
            let calls = fixture.calls.lock().unwrap();
            assert_eq!(calls.len(), 2);
            assert_eq!(calls[0][0], "x:Log/query");
            assert_eq!(
                calls[0][1]["filter"],
                json!({"event":"message-ingest.spam"})
            );
            assert_eq!(calls[0][1]["limit"], 1);
            assert!(calls[0][1].get("anchor").is_none());
            assert_eq!(calls[1][0], "x:Log/get");
        }
        let audited: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE actor='logs-filter-admin' AND action='server.logs.read'").fetch_one(&state.db).await.unwrap();
        assert_eq!(audited, 1);
        task.abort();

        // A native server that returns rows outside the selector must not look like an empty
        // historical result; the projection fails closed.
        let fixture = Arc::new(ServerFixture {
            calls: std::sync::Mutex::new(Vec::new()),
            acknowledgement: json!({"position":0,"ids":["b"]}),
            readback: json!({"list":[{"id":"b","timestamp":"2026-01-01T00:00:00Z","level":"info","event":"message-ingest.spam.extra","details":"queueId = 7"}],"notFound":[]}),
        });
        let (state, task) = server_fixture_state(db, fixture).await;
        let (_, cookie, _) = owner(&state, "logs-filter-admin-2", Role::Admin).await;
        let (status, result) = wire(
            &state,
            Method::GET,
            "/api/v1/server/logs?limit=1&event=message-ingest-spam",
            &[("cookie", &cookie)],
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(result["code"], "stalwart.unavailable");
        assert!(!result.to_string().contains("message-ingest.spam.extra"));
        task.abort();
    }

    struct ServerCacheFixture {
        generation: std::sync::atomic::AtomicUsize,
        queries: std::sync::atomic::AtomicUsize,
        acknowledgement: serde_json::Value,
    }

    async fn server_cache_reply(
        axum::extract::State(fixture): axum::extract::State<Arc<ServerCacheFixture>>,
        Json(request): Json<serde_json::Value>,
    ) -> Json<serde_json::Value> {
        use std::sync::atomic::Ordering;
        let responses: Vec<_> = request["methodCalls"].as_array().unwrap().iter().map(|call| {
            let method = call[0].as_str().unwrap();
            let result = if method == "x:Action/set" { fixture.acknowledgement.clone() }
            else if method.ends_with("/query") { fixture.queries.fetch_add(1, Ordering::SeqCst); json!({"ids":["fixture"],"total":1}) }
            else { json!({"list":[{"id":"fixture","name":if fixture.generation.load(Ordering::SeqCst) == 0 {"example.com"} else {"example.org"}}]}) };
            json!([call[0],result,call[2]])
        }).collect();
        Json(json!({"methodResponses":responses}))
    }

    async fn cached_server_directory_names(state: &AdminState) -> [String; 3] {
        [
            state.directory.accounts(&state.stalwart).await.unwrap()[0]["name"]
                .as_str()
                .unwrap()
                .to_owned(),
            state.directory.lists(&state.stalwart).await.unwrap()[0]["name"]
                .as_str()
                .unwrap()
                .to_owned(),
            state.directory.domains(&state.stalwart).await.unwrap()["fixture"].clone(),
        ]
    }

    async fn native_server_state() -> Arc<AdminState> {
        assert_eq!(
            std::env::var("STARMIN_NATIVE_SERVER_EXCLUSIVE").as_deref(),
            Ok("1")
        );
        let db = database()
            .await
            .expect("PostgreSQL is mandatory for native route proof");
        let mut state = state(db);
        let mutable = Arc::get_mut(&mut state).unwrap();
        mutable.settings.stalwart.base_url = std::env::var("STARMIN_NATIVE_SERVER_URL")
            .unwrap()
            .parse()
            .unwrap();
        assert!(
            matches!(
                mutable.settings.stalwart.base_url.host_str(),
                Some("localhost" | "127.0.0.1")
            ),
            "native regression requires an owned local disposable instance"
        );
        mutable.settings.stalwart.username = "admin".into();
        mutable.settings.stalwart.password_file =
            std::env::var("STARMIN_NATIVE_SERVER_PASSWORD_FILE")
                .unwrap()
                .into();
        mutable.stalwart = crate::stalwart::Stalwart::new(&mutable.settings.stalwart).unwrap();
        mutable.metrics = Arc::new(
            crate::metrics::Metrics::new(
                &mutable.settings.stalwart.metrics,
                &mutable.settings.stalwart,
                mutable.stalwart.clone(),
            )
            .unwrap(),
        );
        state
    }

    async fn native_server_snapshot(state: &AdminState, object: &str) -> serde_json::Value {
        let result = state
            .stalwart
            .manage(&format!("x:{object}/get"), json!({"ids":["singleton"]}))
            .await
            .unwrap();
        assert_eq!(result["list"].as_array().unwrap().len(), 1);
        result["list"][0].clone()
    }

    #[tokio::test]
    #[ignore = "requires an explicitly owned local disposable native instance and PostgreSQL"]
    async fn native_domain_writes_are_audited_and_read_back() {
        let name = "fixture-domain.example.com";
        let state = native_server_state().await;
        let (_, cookie, csrf) = owner(&state, "native-domain-admin", Role::Admin).await;
        let (_, denied_cookie, denied_csrf) =
            owner(&state, "native-domain-denied", Role::Operator).await;
        let headers = [
            ("cookie", cookie.as_str()),
            ("x-csrf-token", csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let denied_headers = [
            ("cookie", denied_cookie.as_str()),
            ("x-csrf-token", denied_csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let path = "/api/v1/admin/domains";
        let request = json!({"name":name,"description":"Fixture"});
        assert_eq!(
            wire(&state, Method::GET, path, &denied_headers, json!(null))
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            wire(&state, Method::POST, path, &denied_headers, request.clone())
                .await
                .0,
            StatusCode::FORBIDDEN
        );

        let (status, created) = wire(&state, Method::POST, path, &headers, request).await;
        assert_eq!(
            status,
            StatusCode::CREATED,
            "domain creation: {}",
            created["code"]
        );
        assert_eq!(created["name"], name);
        assert_eq!(created["enabled"], false);
        assert_eq!(created["dkim"]["mode"], "manual");
        let id = created["id"].as_str().unwrap();
        let target = format!("{path}/{id}");
        let zone_path = format!("{target}/dns-zone");
        assert_eq!(
            wire(
                &state,
                Method::GET,
                &zone_path,
                &denied_headers,
                json!(null)
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        let (status, zone) = wire(&state, Method::GET, &zone_path, &headers, json!(null)).await;
        assert_eq!(status, StatusCode::OK, "DNS zone: {}", zone["code"]);
        assert_eq!(zone["name"], name);
        assert!(
            zone["zone_file"]
                .as_str()
                .is_some_and(|text| text.contains(name) && text.contains("v=spf1"))
        );
        let audited_zone: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM audit_log WHERE actor='native-domain-admin' AND action='domains.dns_zone.read' AND outcome='ok')",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert!(audited_zone);
        let patch = json!({"name":name,"enable":true,"description":"Updated"});
        assert_eq!(
            wire(
                &state,
                Method::PATCH,
                &target,
                &[
                    ("cookie", cookie.as_str()),
                    ("content-type", "application/json")
                ],
                patch.clone(),
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            wire(
                &state,
                Method::PATCH,
                &target,
                &denied_headers,
                patch.clone()
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            wire(
                &state,
                Method::PATCH,
                &target,
                &headers,
                json!({"name":"other.example.com","enable":true})
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        let (status, edited) = wire(&state, Method::PATCH, &target, &headers, patch).await;
        assert_eq!(status, StatusCode::OK, "domain update: {}", edited["code"]);
        assert_eq!(edited["description"], "Updated");
        assert_eq!(edited["enabled"], true);
        let after = state
            .stalwart
            .manage(
                "x:Domain/get",
                json!({"ids":[id],"properties":["dkimManagement","certificateManagement","dnsManagement"]}),
            )
            .await
            .unwrap();
        for property in ["dkimManagement", "certificateManagement", "dnsManagement"] {
            assert_eq!(after["list"][0][property]["@type"], "Manual");
        }
        let (status, inventory) = wire(&state, Method::GET, path, &headers, json!(null)).await;
        assert_eq!(status, StatusCode::OK, "inventory: {}", inventory["code"]);
        assert!(
            inventory["domains"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["id"] == id
                    && row["enabled"] == true
                    && row["dkim"]["mode"] == "manual")
        );
        let audited: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE actor='native-domain-admin' AND action IN ('domains.create','domains.update') AND outcome='ok'").fetch_one(&state.db).await.unwrap();
        assert_eq!(audited, 2);
    }

    #[tokio::test]
    #[ignore = "requires an explicitly owned local disposable native instance and PostgreSQL"]
    async fn native_dkim_size_changes_only_the_selected_policy() {
        let name = "fixture-dkim.example.com";
        let state = native_server_state().await;
        let (_, cookie, csrf) = owner(&state, "native-dkim-admin", Role::Admin).await;
        let (_, denied_cookie, denied_csrf) =
            owner(&state, "native-dkim-denied", Role::Operator).await;
        let headers = [
            ("cookie", cookie.as_str()),
            ("x-csrf-token", csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let denied_headers = [
            ("cookie", denied_cookie.as_str()),
            ("x-csrf-token", denied_csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let created = state
            .stalwart
            .manage_set(
                "Domain",
                json!({"create":{"fixture":{
                    "name":name, "enable":false,
                    "dkimManagement":{
                        "@type":"Automatic", "rsaKeySize":"rsa2048",
                        "algorithms":{"Dkim1RsaSha256":true}
                    },
                    "dnsManagement":{"@type":"Manual"},
                    "certificateManagement":{"@type":"Manual"}
                }}}),
            )
            .await
            .unwrap();
        let id = created["created"]["fixture"]["id"].as_str().unwrap();
        let path = format!("/api/v1/admin/domains/{id}");
        let read = json!({"ids":[id],"properties":[
            "name","enable","dkimManagement","dnsManagement","certificateManagement"
        ]});
        let mut expected = state
            .stalwart
            .manage("x:Domain/get", read.clone())
            .await
            .unwrap();
        assert_eq!(
            expected["list"][0]["dkimManagement"]["rsaKeySize"],
            "rsa2048"
        );
        let change = json!({"name":name,"dkim_rsa_size":{"expected":"rsa2048","size":"rsa3072"}});
        assert_eq!(
            wire(
                &state,
                Method::PATCH,
                &path,
                &denied_headers,
                change.clone()
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            wire(
                &state,
                Method::PATCH,
                &path,
                &headers,
                json!({"name":name,"dkim_rsa_size":{"expected":"rsa4096","size":"rsa3072"}}),
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
        let after_denials = state
            .stalwart
            .manage("x:Domain/get", read.clone())
            .await
            .unwrap();
        assert_eq!(after_denials["list"], expected["list"]);

        let (status, data) = wire(&state, Method::PATCH, &path, &headers, change).await;
        assert_eq!(status, StatusCode::OK, "DKIM size change: {}", data["code"]);
        assert_eq!(
            data["dkim"],
            json!({"mode":"automatic","rsa_key_size":"rsa3072"})
        );
        expected["list"][0]["dkimManagement"]["rsaKeySize"] = json!("rsa3072");
        let after = state.stalwart.manage("x:Domain/get", read).await.unwrap();
        assert_eq!(after["list"], expected["list"]);
        let audited: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_log WHERE actor='native-dkim-admin' AND action='domains.update' \
             AND outcome='ok' AND details->'dkim_rsa_size'->>'size'='rsa3072'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(audited, 1);
    }

    #[tokio::test]
    #[ignore = "requires an explicitly owned local disposable native instance and PostgreSQL"]
    async fn native_directory_groups_and_resources_use_the_scoped_routes() {
        let state = native_server_state().await;
        let (_, cookie, csrf) = owner(&state, "native-directory-admin", Role::Admin).await;
        let (_, readonly_cookie, readonly_csrf) =
            owner(&state, "native-directory-reader", Role::MailSupport).await;
        let headers = [
            ("cookie", cookie.as_str()),
            ("x-csrf-token", csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let readonly_headers = [
            ("cookie", readonly_cookie.as_str()),
            ("x-csrf-token", readonly_csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let domain = "directory-fixture.example.org";
        assert_eq!(
            wire(
                &state,
                Method::POST,
                "/api/v1/admin/domains",
                &headers,
                json!({"name": domain}),
            )
            .await
            .0,
            StatusCode::CREATED
        );
        for (collection, create_fields, kind) in [
            (
                "groups",
                json!({"email": format!("group@{domain}")}),
                "Group",
            ),
            (
                "resources",
                json!({"email": format!("resource@{domain}"), "kind":"equipment", "capacity":3,
                    "location":"Lab", "booking":"automatic"}),
                "Resource",
            ),
        ] {
            let list = format!("/api/v1/native/{collection}");
            assert_eq!(
                wire(
                    &state,
                    Method::POST,
                    &list,
                    &readonly_headers,
                    create_fields.clone()
                )
                .await
                .0,
                StatusCode::FORBIDDEN,
            );
            let (status, created) =
                wire(&state, Method::POST, &list, &headers, create_fields.clone()).await;
            assert_eq!(
                status,
                StatusCode::CREATED,
                "{kind} creation: {}",
                created["code"]
            );
            let id = created["id"].as_str().unwrap();
            let detail = format!("{list}/{id}");
            assert_eq!(created["email"], create_fields["email"]);
            let (listed, rows) =
                wire(&state, Method::GET, &list, &readonly_headers, json!(null)).await;
            assert_eq!(listed, StatusCode::OK, "{kind} list: {}", rows["code"]);
            assert!(
                rows["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["id"] == id)
            );
            let get =
                json!({"ids":[id],"properties":["@type","emailAddress","description","booking"]});
            let before = state
                .stalwart
                .manage("x:Account/get", get.clone())
                .await
                .unwrap();
            let before = &before["list"][0];
            assert_eq!(before["@type"], kind);
            let (updated, record) = wire(
                &state,
                Method::PATCH,
                &detail,
                &headers,
                json!({"description": "Updated fixture"}),
            )
            .await;
            assert_eq!(updated, StatusCode::OK, "{kind} update: {}", record["code"]);
            assert_eq!(record["description"], "Updated fixture");
            let after = state.stalwart.manage("x:Account/get", get).await.unwrap();
            let after = &after["list"][0];
            assert_eq!(after["id"], id);
            assert_eq!(after["emailAddress"], before["emailAddress"]);
            assert_eq!(after["booking"], before["booking"]);
            assert_eq!(after["description"], "Updated fixture");
            let wrong = format!("{detail}?confirm=other%40{domain}");
            assert_eq!(
                wire(&state, Method::DELETE, &wrong, &headers, json!(null))
                    .await
                    .0,
                StatusCode::BAD_REQUEST,
            );
            let target = format!(
                "{detail}?confirm={}",
                create_fields["email"].as_str().unwrap()
            );
            assert_eq!(
                wire(
                    &state,
                    Method::DELETE,
                    &target,
                    &readonly_headers,
                    json!(null)
                )
                .await
                .0,
                StatusCode::FORBIDDEN,
            );
            assert_eq!(
                wire(&state, Method::DELETE, &target, &headers, json!(null))
                    .await
                    .0,
                StatusCode::NO_CONTENT
            );
            assert_eq!(
                wire(&state, Method::GET, &detail, &headers, json!(null))
                    .await
                    .0,
                StatusCode::NOT_FOUND
            );
        }
        let audited: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT action) FROM audit_log \
             WHERE actor='native-directory-admin' AND action LIKE 'native_directory.%' AND outcome='ok'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(audited, 6);
    }

    #[tokio::test]
    #[ignore = "requires an explicitly owned local disposable native instance and PostgreSQL"]
    async fn native_server_settings_save_readback_reload_and_restore() {
        let state = native_server_state().await;
        let (_, cookie, csrf) = owner(&state, "native-admin", Role::Admin).await;
        let headers = [
            ("cookie", cookie.as_str()),
            ("x-csrf-token", csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let (status, baseline) = wire(
            &state,
            Method::GET,
            "/api/v1/server/settings",
            &headers,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let fixtures = [
            (
                "Jmap",
                json!({"section":"jmap","changes":{"maxRequestSize":9_000_001,"maxConcurrentRequests":9,"maxUploadSize":12_000_001,"maxConcurrentUploads":5,"maxMethodCalls":17}}),
            ),
            (
                "Imap",
                json!({"section":"imap","changes":{"maxConcurrentConnections":19,"rateLimit":{"count":1700,"period":61000},"maxRequestSize":51_000_001,"anonymousTimeout":65000,"authenticatedTimeout":1_900_000,"idleTimeout":1_950_000}}),
            ),
            (
                "Http",
                json!({"section":"http","changes":{"rateLimitAuthenticated":{"count":1800,"period":61000},"rateLimitAnonymous":{"count":91,"period":62000}}}),
            ),
            (
                "DataRetention",
                json!({"section":"retention","changes":{"holdTracesFor":86_400_001,"maxChangesHistory":31_000_001}}),
            ),
        ];
        let mut failures = Vec::new();
        for (object, fixture) in fixtures {
            let mut before = native_server_snapshot(&state, object).await;
            let (status, saved) = wire(
                &state,
                Method::PATCH,
                "/api/v1/server/settings",
                &headers,
                fixture.clone(),
            )
            .await;
            if status != StatusCode::OK
                || saved["saved"] != true
                || saved["activation"] != "pending_reload"
            {
                failures.push(format!("save {object}: HTTP {}", status.as_u16()));
            }
            let mut after = native_server_snapshot(&state, object).await;
            for (key, value) in fixture["changes"].as_object().unwrap() {
                if after[key] != *value {
                    failures.push(format!("readback {object}.{key}"));
                }
                before.as_object_mut().unwrap().remove(key);
                after.as_object_mut().unwrap().remove(key);
            }
            if before != after {
                failures.push(format!("unexposed properties changed for {object}"));
            }
        }
        let (status, result) = wire(
            &state,
            Method::POST,
            "/api/v1/server/actions",
            &headers,
            json!({"action":"reload-settings","confirm":true}),
        )
        .await;
        if status != StatusCode::OK || result["acknowledged"] != true {
            failures.push("reload not acknowledged".into());
        }
        // Always restore every plain-section fixture before asserting accumulated results.
        native_restore_server_fixture(&state, &headers, &baseline).await;
        assert!(
            failures.is_empty(),
            "native regression failed; baseline restored: {failures:?}"
        );
    }

    #[tokio::test]
    #[ignore = "requires an explicitly owned local disposable native instance and PostgreSQL"]
    #[expect(
        clippy::too_many_lines,
        reason = "One native route check keeps readback, restore, role denial and audit together."
    )]
    async fn native_telemetry_readback_operation_and_role_denial() {
        let state = native_server_state().await;
        let (_, cookie, csrf) = owner(&state, "native-telemetry-admin", Role::Admin).await;
        let headers = [
            ("cookie", cookie.as_str()),
            ("x-csrf-token", csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let (status, view) = wire(
            &state,
            Method::GET,
            "/api/v1/server/telemetry",
            &headers,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let tracer = view["tracers"]
            .as_array()
            .and_then(|tracers| tracers.first())
            .expect("native telemetry has at least one tracer")
            .clone();
        let id = tracer["id"].as_str().unwrap().to_owned();
        let baseline_level = tracer["level"].as_str().unwrap().to_owned();
        let baseline_enabled = tracer["enabled"].as_bool().unwrap();
        let level = if baseline_level == "debug" {
            "info"
        } else {
            "debug"
        };
        let mut failures = Vec::new();
        let (status, saved) = wire(
            &state,
            Method::PATCH,
            &format!("/api/v1/server/telemetry/tracers/{id}"),
            &headers,
            json!({"level": level}),
        )
        .await;
        if status != StatusCode::OK || saved["activation"] != "pending_reload" {
            failures.push(format!("tracer update: HTTP {}", status.as_u16()));
        }
        let readback = saved["telemetry"]["tracers"]
            .as_array()
            .and_then(|tracers| tracers.iter().find(|tracer| tracer["id"] == id))
            .and_then(|tracer| tracer["level"].as_str());
        if readback != Some(level) {
            failures.push("tracer readback".into());
        }
        // Restore the tracer before asserting accumulated results.
        let (status, _) = wire(
            &state,
            Method::PATCH,
            &format!("/api/v1/server/telemetry/tracers/{id}"),
            &headers,
            json!({"level": baseline_level, "enable": baseline_enabled}),
        )
        .await;
        if status != StatusCode::OK {
            failures.push(format!("tracer restore: HTTP {}", status.as_u16()));
        }

        let (_, server_cookie, server_csrf) =
            owner(&state, "native-telemetry-server-admin", Role::ServerAdmin).await;
        let server_headers = [
            ("cookie", server_cookie.as_str()),
            ("x-csrf-token", server_csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let (status, denied) = wire(
            &state,
            Method::GET,
            "/api/v1/server/telemetry",
            &server_headers,
            json!(null),
        )
        .await;
        if status != StatusCode::FORBIDDEN {
            failures.push(format!(
                "telemetry read role denial: HTTP {}",
                status.as_u16()
            ));
        }
        if denied["code"] != "auth.forbidden" {
            failures.push("telemetry read role denial body".into());
        }
        let (status, _) = wire(
            &state,
            Method::PATCH,
            &format!("/api/v1/server/telemetry/tracers/{id}"),
            &server_headers,
            json!({"level": level}),
        )
        .await;
        if status != StatusCode::FORBIDDEN {
            failures.push(format!(
                "telemetry write role denial: HTTP {}",
                status.as_u16()
            ));
        }

        let audited: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM audit_log WHERE action IN ('server.telemetry.read', 'server.telemetry.tracer.update') AND outcome = 'ok'",
        )
        .fetch_all(&state.db)
        .await
        .unwrap();
        if !audited
            .iter()
            .any(|action| action == "server.telemetry.read")
            || !audited
                .iter()
                .any(|action| action == "server.telemetry.tracer.update")
        {
            failures.push("telemetry audit rows".into());
        }
        assert!(
            failures.is_empty(),
            "native telemetry regression failed: {failures:?}"
        );
    }

    #[tokio::test]
    #[ignore = "requires an explicitly owned local disposable native instance and PostgreSQL"]
    #[expect(
        clippy::too_many_lines,
        reason = "One native route check keeps creation, readback, role denial, deletion and audit together."
    )]
    async fn native_event_levels_create_update_delete_and_role_denial() {
        let state = native_server_state().await;
        let (_, cookie, csrf) = owner(&state, "native-event-level-admin", Role::Admin).await;
        let headers = [
            ("cookie", cookie.as_str()),
            ("x-csrf-token", csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let (status, view) = wire(
            &state,
            Method::GET,
            "/api/v1/server/telemetry",
            &headers,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let baseline: Vec<&str> = view["eventLevels"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["event"].as_str())
            .collect();
        let event = ["auth.failed", "auth.success", "acme.auth-start"]
            .into_iter()
            .find(|event| !baseline.contains(event))
            .expect("fixture has a free event for the override test");

        let (status, created) = wire(
            &state,
            Method::POST,
            "/api/v1/server/telemetry/event-levels",
            &headers,
            json!({"event": event, "level": "disable"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(created["activation"], "pending_reload");
        let entry = created["telemetry"]["eventLevels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["event"] == event)
            .expect("created override is in the readback");
        let id = entry["id"].as_str().unwrap().to_owned();
        assert_eq!(entry["level"], "disable");

        let (status, duplicate) = wire(
            &state,
            Method::POST,
            "/api/v1/server/telemetry/event-levels",
            &headers,
            json!({"event": event, "level": "info"}),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(duplicate["code"], "server.event_level_exists");

        let (status, updated) = wire(
            &state,
            Method::PATCH,
            &format!("/api/v1/server/telemetry/event-levels/{id}"),
            &headers,
            json!({"level": "trace"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let readback = updated["telemetry"]["eventLevels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == id);
        assert_eq!(
            readback.and_then(|entry| entry["level"].as_str()),
            Some("trace")
        );

        let (_, server_cookie, server_csrf) =
            owner(&state, "native-event-level-server", Role::ServerAdmin).await;
        let server_headers = [
            ("cookie", server_cookie.as_str()),
            ("x-csrf-token", server_csrf.as_str()),
            ("content-type", "application/json"),
        ];
        for method in [Method::PATCH, Method::DELETE] {
            let (status, _) = wire(
                &state,
                method,
                &format!("/api/v1/server/telemetry/event-levels/{id}"),
                &server_headers,
                json!({"level": "info"}),
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN);
        }

        let (status, deleted) = wire(
            &state,
            Method::DELETE,
            &format!("/api/v1/server/telemetry/event-levels/{id}"),
            &headers,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            !deleted["telemetry"]["eventLevels"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["id"] == id)
        );

        let audited: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM audit_log WHERE action IN ('server.telemetry.event-level.create', 'server.telemetry.event-level.update', 'server.telemetry.event-level.delete') AND outcome = 'ok'",
        )
        .fetch_all(&state.db)
        .await
        .unwrap();
        for action in [
            "server.telemetry.event-level.create",
            "server.telemetry.event-level.update",
            "server.telemetry.event-level.delete",
        ] {
            assert!(
                audited.iter().any(|row| row == action),
                "missing audit row {action}"
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires an explicitly owned local disposable native instance and PostgreSQL"]
    async fn native_task_reschedule_keeps_task_fields_and_enforces_roles() {
        let state = native_server_state().await;
        let (_, admin_cookie, admin_csrf) = owner(&state, "native-task-admin", Role::Admin).await;
        let (_, reader_cookie, reader_csrf) =
            owner(&state, "native-task-reader", Role::ServerAdmin).await;
        let headers = |cookie, csrf| {
            [
                ("cookie", cookie),
                ("x-csrf-token", csrf),
                ("content-type", "application/json"),
            ]
        };
        let admin = headers(admin_cookie.as_str(), admin_csrf.as_str());
        let reader = headers(reader_cookie.as_str(), reader_csrf.as_str());
        let now = chrono::Utc::now();
        let due = |hours| {
            (now + chrono::TimeDelta::hours(hours))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        };
        let created = state
            .stalwart
            .manage_set(
                "Task",
                json!({"create":{"fixture":{
                    "@type":"StoreMaintenance", "maintenanceType":"resetRateLimiters",
                    "status":{"@type":"Pending", "due":due(2)}
                }}}),
            )
            .await
            .unwrap();
        let id = created["created"]["fixture"]["id"].as_str().unwrap();
        let read = json!({"ids":[id],"properties":["@type","maintenanceType","status"]});
        let before = state
            .stalwart
            .manage("x:Task/get", read.clone())
            .await
            .unwrap();
        assert!(before["list"][0]["status"]["createdAt"].is_string());
        assert_eq!(before["list"][0]["status"]["due"], due(2));

        let (status, listed) =
            wire(&state, Method::GET, "/api/v1/tasks", &admin, json!(null)).await;
        assert_eq!(status, StatusCode::OK);
        let task = listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap();
        let action = format!("/api/v1/tasks/{id}/reschedule");
        let body = json!({"expected":task, "due_at":due(4)});
        assert_eq!(
            wire(&state, Method::POST, &action, &reader, body.clone())
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        let (status, updated) = wire(&state, Method::POST, &action, &admin, body.clone()).await;
        assert_eq!(status, StatusCode::OK, "reschedule: {}", updated["code"]);
        let mut intended = task.clone();
        intended["due_at"] = json!(due(4));
        assert_eq!(updated, intended);
        let (status, stale) = wire(&state, Method::POST, &action, &admin, body).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(stale["code"], "tasks.stale");
        let after = state.stalwart.manage("x:Task/get", read).await.unwrap();
        let mut stored = before["list"][0].clone();
        stored["status"]["due"] = json!(due(4));
        assert_eq!(after["list"][0], stored);

        let audited: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_log \
             WHERE action='tasks.reschedule' AND actor='native-task-admin' AND target=$1 AND outcome='ok'",
        )
        .bind(id)
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(audited, 1);
        state
            .stalwart
            .manage_set("Task", json!({"destroy":[id]}))
            .await
            .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires an explicitly owned local disposable native instance and PostgreSQL"]
    async fn native_tls_metadata_readback_and_role_denial() {
        let state = native_server_state().await;
        let (_, cookie, csrf) = owner(&state, "native-tls-admin", Role::Admin).await;
        let headers = [
            ("cookie", cookie.as_str()),
            ("x-csrf-token", csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let (status, view) = wire(
            &state,
            Method::GET,
            "/api/v1/server/tls",
            &headers,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let response_text = serde_json::to_string(&view).unwrap();
        for secret in [
            "BEGIN CERTIFICATE",
            "BEGIN PRIVATE KEY",
            "PRIVATE_ACCOUNT_KEY",
        ] {
            assert!(
                !response_text.contains(secret),
                "secret marker reached the TLS view"
            );
        }
        for certificate in view["certificates"].as_array().unwrap() {
            let allowed = [
                "id",
                "issuer",
                "subjectAlternativeNames",
                "notValidBefore",
                "notValidAfter",
            ];
            assert!(
                certificate
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|key| allowed.contains(&key.as_str()))
            );
            assert!(certificate["id"].as_str().is_some_and(|id| !id.is_empty()));
            assert!(
                certificate["issuer"]
                    .as_str()
                    .is_some_and(|issuer| !issuer.is_empty())
            );
            assert!(certificate["subjectAlternativeNames"].is_array());
            assert!(certificate["notValidBefore"].as_str().is_some());
            assert!(certificate["notValidAfter"].as_str().is_some());
        }
        for provider in view["acmeProviders"].as_array().unwrap() {
            let allowed = [
                "id",
                "description",
                "challengeType",
                "renewBefore",
                "reuseKey",
            ];
            assert!(
                provider
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|key| allowed.contains(&key.as_str()))
            );
            assert!(provider["id"].as_str().is_some_and(|id| !id.is_empty()));
            assert!(provider["description"].as_str().is_some());
            assert!(provider["challengeType"].as_str().is_some());
            assert!(provider["renewBefore"].as_str().is_some());
            assert!(provider["reuseKey"].is_boolean());
        }

        let (_, server_cookie, server_csrf) =
            owner(&state, "native-tls-server-admin", Role::ServerAdmin).await;
        let server_headers = [
            ("cookie", server_cookie.as_str()),
            ("x-csrf-token", server_csrf.as_str()),
        ];
        let (status, denied) = wire(
            &state,
            Method::GET,
            "/api/v1/server/tls",
            &server_headers,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(denied["code"], "auth.forbidden");

        let audited: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_log WHERE action = 'server.tls.read' AND outcome = 'ok'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert!(audited >= 1);
    }

    #[tokio::test]
    #[ignore = "requires an explicitly owned local disposable native instance and PostgreSQL"]
    async fn native_cluster_inventory_includes_the_first_lease() {
        let state = native_server_state().await;
        let (_, admin_cookie, _) = owner(&state, "native-cluster-admin", Role::Admin).await;
        let (_, reader_cookie, _) = owner(&state, "native-cluster-reader", Role::ServerAdmin).await;
        let path = "/api/v1/server/cluster";
        let (status, data) = wire(
            &state,
            Method::GET,
            path,
            &[("cookie", admin_cookie.as_str())],
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "cluster read: {}", data["code"]);
        let nodes = data["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0]["nodeId"], 0);
        assert_eq!(nodes[0]["status"], "active");
        assert!(nodes[0]["lastRenewal"].is_string());
        assert_eq!(nodes[0].as_object().unwrap().len(), 4);
        let (denied, _) = wire(
            &state,
            Method::GET,
            path,
            &[("cookie", reader_cookie.as_str())],
            json!(null),
        )
        .await;
        assert_eq!(denied, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    #[ignore = "requires an explicitly owned local disposable native instance and PostgreSQL"]
    async fn native_arf_inventory_distinguishes_empty_from_denied() {
        let state = native_server_state().await;
        let (_, admin_cookie, _) = owner(&state, "native-arf-admin", Role::Admin).await;
        let (_, reader_cookie, _) = owner(&state, "native-arf-reader", Role::ServerAdmin).await;
        let path = "/api/v1/tasks/reports?source=arf";
        let (status, data) = wire(
            &state,
            Method::GET,
            path,
            &[("cookie", admin_cookie.as_str())],
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "ARF inventory: {}", data["code"]);
        assert_eq!(
            data,
            json!({"total":0, "items":[], "sources":[{
                "kind":"arf", "direction":"received", "total":0,
                "returned":0, "bounded":false, "state":"empty"
            }]})
        );
        let (denied, _) = wire(
            &state,
            Method::GET,
            path,
            &[("cookie", reader_cookie.as_str())],
            json!(null),
        )
        .await;
        assert_eq!(denied, StatusCode::FORBIDDEN);
        let audited: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_log \
             WHERE action='tasks.reports.read' AND actor='native-arf-admin' \
             AND details->>'source'='arf' AND outcome='ok'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(audited, 1);
    }

    async fn native_restore_server_fixture(
        state: &Arc<AdminState>,
        headers: &[(&str, &str)],
        baseline: &serde_json::Value,
    ) {
        for section in baseline["settings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|section| {
                matches!(
                    section["section"].as_str(),
                    Some("jmap" | "imap" | "http" | "retention")
                )
            })
        {
            let (status, _) = wire(
                state,
                Method::PATCH,
                "/api/v1/server/settings",
                headers,
                section.clone(),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "fixture baseline must be restored");
        }
        assert_eq!(
            wire(
                state,
                Method::POST,
                "/api/v1/server/actions",
                headers,
                json!({"action":"reload-settings","confirm":true})
            )
            .await
            .0,
            StatusCode::OK
        );
        let (status, restored) = wire(
            state,
            Method::GET,
            "/api/v1/server/settings",
            headers,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(restored["settings"], baseline["settings"]);
    }

    #[tokio::test]
    async fn server_directory_invalidation_requires_acknowledged_relevant_action() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        for (action, acknowledgement, expected_status, invalidated) in [
            (
                "reload-settings",
                json!({"created":{"operation":{"id":"fixture"}}}),
                StatusCode::OK,
                true,
            ),
            (
                "invalidate-caches",
                json!({"created":{"operation":{"id":"fixture"}}}),
                StatusCode::OK,
                true,
            ),
            (
                "invalidate-negative-caches",
                json!({"created":{"operation":{"id":"fixture"}}}),
                StatusCode::OK,
                false,
            ),
            (
                "reload-settings",
                json!({"notCreated":{"operation":{"type":"forbidden"}}}),
                StatusCode::CONFLICT,
                false,
            ),
            ("reload-settings", json!({}), StatusCode::BAD_GATEWAY, false),
        ] {
            let Some(db) = database().await else {
                return;
            };
            let fixture = Arc::new(ServerCacheFixture {
                generation: AtomicUsize::new(0),
                queries: AtomicUsize::new(0),
                acknowledgement,
            });
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let router = Router::new()
                .route("/jmap/", axum::routing::post(server_cache_reply))
                .with_state(fixture.clone());
            let task = tokio::spawn(async move {
                axum::serve(listener, router).await.unwrap();
            });
            let mut state = state(db);
            let mutable = Arc::get_mut(&mut state).unwrap();
            mutable.settings.stalwart.base_url = format!("http://{address}").parse().unwrap();
            mutable.stalwart = crate::stalwart::Stalwart::new(&mutable.settings.stalwart).unwrap();
            let (_, cookie, csrf) = owner(&state, "cache-admin", Role::Admin).await;
            assert_eq!(
                cached_server_directory_names(&state).await,
                ["example.com"; 3]
            );
            fixture.generation.store(1, Ordering::SeqCst);
            assert_eq!(
                wire(
                    &state,
                    Method::POST,
                    "/api/v1/server/actions",
                    &[
                        ("cookie", &cookie),
                        ("x-csrf-token", &csrf),
                        ("content-type", "application/json")
                    ],
                    json!({"action":action,"confirm":true})
                )
                .await
                .0,
                expected_status
            );
            assert_eq!(
                cached_server_directory_names(&state).await,
                [if invalidated {
                    "example.org"
                } else {
                    "example.com"
                }; 3]
            );
            assert_eq!(
                fixture.queries.load(Ordering::SeqCst),
                if invalidated { 6 } else { 3 }
            );
            task.abort();
        }
    }

    #[tokio::test]
    async fn rest_credentials_do_not_cross_browser_boundaries() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (_, cookie, csrf) = owner(&state, "api-boundaries", Role::Admin).await;
        let (_, created) = mint(&state, &cookie, &csrf, vec![Capability::ManageUsers]).await;
        let bearer = format!("Bearer {}", created["secret"].as_str().unwrap());
        // Invalid credentials never fall back to a valid browser administrator cookie.
        assert_eq!(
            wire(
                &state,
                Method::GET,
                "/api/v1/users",
                &[("authorization", "Bearer invalid"), ("cookie", &cookie)],
                json!(null)
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            wire(
                &state,
                Method::GET,
                "/api/v1/users",
                &[("authorization", &bearer), ("authorization", &bearer)],
                json!(null)
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            wire(
                &state,
                Method::GET,
                "/api/v1/users",
                &[
                    ("authorization", &bearer),
                    ("origin", "https://other.example.org")
                ],
                json!(null)
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        for path in ["/api/v1/auth/me", "/api/v1/auth/config", "/api/v1/tokens"] {
            assert_eq!(
                wire(
                    &state,
                    Method::GET,
                    path,
                    &[("authorization", &bearer), ("cookie", &cookie)],
                    json!(null)
                )
                .await
                .0,
                StatusCode::UNAUTHORIZED,
                "{path}"
            );
        }
        for path in [
            "/api/v1/auth/logout",
            "/api/v1/auth/login",
            "/api/v1/tokens",
            "/api/v1/tokens/1/revoke",
        ] {
            assert_eq!(
                wire(
                    &state,
                    Method::POST,
                    path,
                    &[
                        ("authorization", &bearer),
                        ("cookie", &cookie),
                        ("x-csrf-token", &csrf),
                        ("content-type", "application/json")
                    ],
                    json!({})
                )
                .await
                .0,
                StatusCode::UNAUTHORIZED,
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn rest_current_grants_and_token_lifecycle() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (id, cookie, csrf) = owner(&state, "api-lifecycle", Role::Admin).await;
        let (_, created) = mint(&state, &cookie, &csrf, vec![Capability::ManageUsers]).await;
        let bearer = format!("Bearer {}", created["secret"].as_str().unwrap());
        sqlx::query("UPDATE users SET role='observer' WHERE id=$1")
            .bind(id)
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            wire(
                &state,
                Method::GET,
                "/api/v1/users",
                &[("authorization", &bearer)],
                json!(null)
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        sqlx::query("UPDATE users SET role='admin', disabled=true WHERE id=$1")
            .bind(id)
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            wire(
                &state,
                Method::GET,
                "/api/v1/users",
                &[("authorization", &bearer)],
                json!(null)
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        sqlx::query("UPDATE users SET disabled=false WHERE id=$1")
            .bind(id)
            .execute(&state.db)
            .await
            .unwrap();
        sqlx::query("UPDATE api_tokens SET created_at=clock_timestamp()-interval '1 hour', expires_at=clock_timestamp()-interval '1 second'")
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            wire(
                &state,
                Method::GET,
                "/api/v1/users",
                &[("authorization", &bearer)],
                json!(null)
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        sqlx::query("UPDATE api_tokens SET expires_at=clock_timestamp()+interval '1 hour', revoked_at=clock_timestamp()").execute(&state.db).await.unwrap();
        assert_eq!(
            wire(
                &state,
                Method::GET,
                "/api/v1/users",
                &[("authorization", &bearer)],
                json!(null)
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn opaque_stored_credentials_work_for_rest_and_mcp() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (_, cookie, csrf) = owner(&state, "stored-owner", Role::Admin).await;
        let (_, created) = mint(&state, &cookie, &csrf, vec![Capability::ManageUsers]).await;
        assert!(
            created["secret"]
                .as_str()
                .unwrap()
                .starts_with("starmin_api_")
        );
        let stored_secret = format!("starmin_mcp_{}", random_token());
        sqlx::query("UPDATE api_tokens SET token_hash=$1 WHERE id=$2")
            .bind(token_hash(&stored_secret))
            .bind(created["item"]["id"].as_i64().unwrap())
            .execute(&state.db)
            .await
            .unwrap();
        let bearer = format!("Bearer {stored_secret}");
        assert_eq!(
            wire(
                &state,
                Method::GET,
                "/api/v1/users",
                &[("authorization", &bearer)],
                json!(null)
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(rpc(&state, &stored_secret, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}})).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn served_openapi_and_swagger_match_the_token_catalogue() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (_, cookie, _) = owner(&state, "docs-owner", Role::Admin).await;
        let (status, list) = wire(
            &state,
            Method::GET,
            "/api/v1/tokens",
            &[("cookie", &cookie)],
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list["api_url"], "https://example.com/api/v1");
        assert_eq!(
            list["openapi_url"],
            "https://example.com/api/v1/openapi.json"
        );
        assert_eq!(list["swagger_url"], "https://example.com/api/v1/docs/");
        let (status, document) = wire(
            &state,
            Method::GET,
            "/api/v1/openapi.json",
            &[],
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            document["components"]["securitySchemes"]["apiToken"]["scheme"],
            "bearer"
        );
        assert_eq!(
            document["paths"]["/api/v1/users"]["get"]["security"],
            json!([{"apiToken":[]}])
        );
        assert_eq!(
            document["paths"]["/api/v1/mcp"]["post"]["security"],
            json!([{"apiToken":[]}])
        );
        assert!(document["paths"]["/api/v1/tokens"]["post"]["security"].is_null());
        for path in [
            "/api/v1/docs/",
            "/api/v1/docs/swagger-ui-bundle.js",
            "/api/v1/docs/swagger-ui.css",
        ] {
            assert_eq!(
                wire(&state, Method::GET, path, &[], json!(null)).await.0,
                StatusCode::OK,
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn owner_scope_mint_validation_and_audit_redaction() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (_, cookie, csrf) = owner(&state, "observer", Role::Observer).await;
        let (status, denied) = mint(&state, &cookie, &csrf, vec![Capability::ReadMail]).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(denied["code"], "tokens.scope_denied");
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM api_tokens")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(count, 0);
        assert_eq!(
            mint(&state, &cookie, "wrong", vec![Capability::ViewDirectory])
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        let (status, created) = mint(&state, &cookie, &csrf, vec![Capability::ViewDirectory]).await;
        assert_eq!(status, StatusCode::CREATED);
        let id = created["item"]["id"].as_i64().unwrap();
        let secret = created["secret"].as_str().unwrap();
        let stored: Vec<u8> = sqlx::query_scalar("SELECT token_hash FROM api_tokens WHERE id=$1")
            .bind(id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(stored, token_hash(secret));
        let audit: Vec<serde_json::Value> = sqlx::query_scalar("SELECT details FROM audit_log")
            .fetch_all(&state.db)
            .await
            .unwrap();
        assert!(
            audit
                .iter()
                .all(|value| !value.to_string().contains(secret))
        );
    }

    #[tokio::test]
    async fn owner_visibility_revocation_and_browser_boundary() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (_, cookie, csrf) = owner(&state, "observer", Role::Observer).await;
        let (_, other_cookie, other_csrf) = owner(&state, "other", Role::Admin).await;
        let (_, created) = mint(&state, &cookie, &csrf, vec![Capability::ViewDirectory]).await;
        let id = created["item"]["id"].as_i64().unwrap();
        let secret = created["secret"].as_str().unwrap();
        let (_, list) = wire(
            &state,
            Method::GET,
            "/api/v1/tokens",
            &[("cookie", &cookie)],
            json!(null),
        )
        .await;
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
        assert!(list["items"][0].get("secret").is_none());
        assert_eq!(list["mcp_url"], "https://example.com/api/v1/mcp");
        let (_, list) = wire(
            &state,
            Method::GET,
            "/api/v1/tokens",
            &[("cookie", &other_cookie)],
            json!(null),
        )
        .await;
        assert_eq!(list["items"].as_array().unwrap().len(), 0);
        let revoke = format!("/api/v1/tokens/{id}/revoke");
        assert_eq!(
            wire(
                &state,
                Method::POST,
                &revoke,
                &[("cookie", &other_cookie), ("x-csrf-token", &other_csrf)],
                json!(null)
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        let bearer = format!("Bearer {secret}");
        assert_eq!(
            wire(
                &state,
                Method::GET,
                "/api/v1/users",
                &[("authorization", &bearer), ("cookie", &other_cookie)],
                json!(null)
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        for _ in 0..2 {
            assert_eq!(
                wire(
                    &state,
                    Method::POST,
                    &revoke,
                    &[("cookie", &cookie), ("x-csrf-token", &csrf)],
                    json!(null)
                )
                .await
                .0,
                StatusCode::OK
            );
        }
        assert_eq!(
            rpc(
                &state,
                secret,
                json!({"jsonrpc":"2.0","id":1,"method":"ping"})
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn stale_extracted_grants_cannot_mint_and_retirement_cascades() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (observer, cookie, csrf) = owner(&state, "observer", Role::Observer).await;
        mint(&state, &cookie, &csrf, vec![Capability::ViewDirectory]).await;
        let extracted = Operator {
            user_id: observer,
            login: "observer".into(),
            name: "Observer".into(),
            role: Role::Admin,
            delegation: None,
            csrf_token: String::new(),
            ip: None,
        };
        let result = token_create(
            State(state.clone()),
            extracted,
            Ok(Json(CreateToken {
                name: "stale".into(),
                capabilities: vec![Capability::ManageUsers],
                expires_at: Utc::now() + Duration::days(1),
            })),
        )
        .await;
        assert!(matches!(result, Err(AppError::TokenScopeDenied)));
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(observer)
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM api_tokens WHERE owner_id=$1")
                .bind(observer)
                .fetch_one(&state.db)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn stateless_initialize_list_and_canonical_audited_call() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (admin, cookie, csrf) = owner(&state, "admin", Role::Admin).await;
        let (_, created) = mint(&state, &cookie, &csrf, Capability::all()).await;
        let secret = created["secret"].as_str().unwrap();
        let (_, initialized) = rpc(&state, secret, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"unknown","capabilities":{},"clientInfo":{"name":"Example","version":"1"}}})).await;
        assert_eq!(initialized["result"]["protocolVersion"], "2025-11-25");
        let (status, body) = rpc(
            &state,
            secret,
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert!(body.is_null());
        let (_, list) = rpc(
            &state,
            secret,
            json!({"jsonrpc":"2.0","id":"list","method":"tools/list"}),
        )
        .await;
        assert!(
            list["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == "users")
        );
        let call = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"users","arguments":{}}});
        let (_, result) = rpc(&state, secret, call.clone()).await;
        assert_eq!(result["result"]["isError"], false);
        assert_eq!(
            result["result"]["structuredContent"]["body"]["items"][0]["id"],
            admin
        );
        let details: serde_json::Value = sqlx::query_scalar(
            "SELECT details FROM audit_log WHERE action='users.list' ORDER BY id DESC LIMIT 1",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(details["api_token_id"], created["item"]["id"]);
        let (_, reduced) = mint(&state, &cookie, &csrf, vec![Capability::ViewDirectory]).await;
        let (_, denied) = rpc(&state, reduced["secret"].as_str().unwrap(), call).await;
        assert_eq!(denied["result"]["isError"], true);
    }

    #[tokio::test]
    async fn wire_protocol_failure_states() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (_, cookie, csrf) = owner(&state, "admin", Role::Admin).await;
        let (_, created) = mint(&state, &cookie, &csrf, Capability::all()).await;
        let secret = created["secret"].as_str().unwrap();
        for (request, code) in [
            (json!({"jsonrpc":"2.0","id":4,"method":"unknown"}), -32601),
            (
                json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"token_create"}}),
                -32602,
            ),
            (
                json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"users","arguments":{"host":"https://example.org"}}}),
                -32602,
            ),
            (
                json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"accounts_list","arguments":{"query":{"page":null}}}}),
                -32602,
            ),
            (
                json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"account_facets","arguments":{"query":{"column":null}}}}),
                -32602,
            ),
            (
                json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"accounts_details","arguments":{"path":{"id":null}}}}),
                -32602,
            ),
        ] {
            assert_eq!(rpc(&state, secret, request).await.1["error"]["code"], code);
        }
        assert_eq!(
            rpc(
                &state,
                secret,
                json!({"jsonrpc":"2.0","id":null,"method":"ping"})
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        let (status, body) = rpc(
            &state,
            secret,
            json!({"jsonrpc":"2.0","method":"notifications/initialized","params":[]}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.is_null());
        let bearer = format!("Bearer {secret}");
        let headers = [
            ("authorization", bearer.as_str()),
            ("accept", "application/json, text/event-stream"),
            ("content-type", "application/json"),
        ];
        assert_eq!(
            wire(
                &state,
                Method::POST,
                "/api/v1/mcp",
                &headers,
                json!({"jsonrpc":"2.0","id":5,"method":"ping"})
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(wire(&state, Method::POST, "/api/v1/mcp", &headers, json!({"jsonrpc":"2.0","id":6,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"Example","version":"1"}}})).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn wire_http_failure_states() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (_, cookie, csrf) = owner(&state, "admin", Role::Admin).await;
        let (_, created) = mint(&state, &cookie, &csrf, Capability::all()).await;
        let secret = created["secret"].as_str().unwrap();
        let bearer = format!("Bearer {secret}");
        for method in [Method::GET, Method::DELETE] {
            assert_eq!(
                wire(
                    &state,
                    method.clone(),
                    "/api/v1/mcp",
                    &[("authorization", &bearer)],
                    json!(null)
                )
                .await
                .0,
                StatusCode::METHOD_NOT_ALLOWED
            );
            assert_eq!(
                wire(
                    &state,
                    method,
                    "/api/v1/mcp",
                    &[
                        ("authorization", &bearer),
                        ("origin", "https://example.org")
                    ],
                    json!(null)
                )
                .await
                .0,
                StatusCode::FORBIDDEN
            );
        }
        let cases = [
            (vec![("cookie", cookie.as_str())], StatusCode::UNAUTHORIZED),
            (
                vec![
                    ("authorization", bearer.as_str()),
                    ("accept", "application/json"),
                ],
                StatusCode::NOT_ACCEPTABLE,
            ),
            (
                vec![
                    ("authorization", bearer.as_str()),
                    ("accept", "application/json, text/event-stream"),
                    ("content-type", "text/plain"),
                ],
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ),
            (
                vec![
                    ("authorization", bearer.as_str()),
                    ("accept", "application/json, text/event-stream"),
                    ("content-type", "application/json"),
                    ("mcp-protocol-version", "unknown"),
                ],
                StatusCode::BAD_REQUEST,
            ),
            (
                vec![
                    ("authorization", bearer.as_str()),
                    ("authorization", bearer.as_str()),
                ],
                StatusCode::UNAUTHORIZED,
            ),
            (
                vec![
                    ("authorization", bearer.as_str()),
                    ("origin", "https://example.org"),
                ],
                StatusCode::FORBIDDEN,
            ),
        ];
        for (headers, status) in cases {
            assert_eq!(
                wire(&state, Method::POST, "/api/v1/mcp", &headers, json!(null))
                    .await
                    .0,
                status
            );
        }
    }

    #[tokio::test]
    async fn demotion_disable_expiry_and_restore_are_immediate() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (admin, cookie, csrf) = owner(&state, "admin", Role::Admin).await;
        let (_, created) = mint(&state, &cookie, &csrf, Capability::all()).await;
        let secret = created["secret"].as_str().unwrap();
        let call = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"users","arguments":{}}});
        sqlx::query("UPDATE users SET role='observer' WHERE id=$1")
            .bind(admin)
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            rpc(&state, secret, call.clone()).await.1["result"]["isError"],
            true
        );
        sqlx::query("UPDATE users SET role='admin', disabled=true WHERE id=$1")
            .bind(admin)
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            rpc(&state, secret, call.clone()).await.0,
            StatusCode::UNAUTHORIZED
        );
        sqlx::query("UPDATE users SET disabled=false WHERE id=$1")
            .bind(admin)
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            rpc(&state, secret, call.clone()).await.1["result"]["isError"],
            false
        );
        sqlx::query(
            "UPDATE api_tokens SET expires_at=created_at+interval '1 microsecond' WHERE id=$1",
        )
        .bind(created["item"]["id"].as_i64().unwrap())
        .execute(&state.db)
        .await
        .unwrap();
        assert_eq!(rpc(&state, secret, call).await.0, StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn token_validation_and_canonical_catalogue() {
        assert_eq!(Capability::all().len(), 18);
        for capability in Capability::all() {
            let value = serde_json::to_value(capability).unwrap();
            assert!(
                include_str!("../../../docs/api-tokens.md")
                    .contains(&format!("`{}`", value.as_str().unwrap()))
            );
        }
        let now = Utc::now();
        let mut change = CreateToken {
            name: " test ".into(),
            capabilities: vec![Capability::ViewDirectory],
            expires_at: now + Duration::days(1),
        };
        validate(&mut change, now).unwrap();
        assert_eq!(change.name, "test");
        change.capabilities.push(Capability::ViewDirectory);
        assert_eq!(
            validate(&mut change, now).unwrap_err().code(),
            "tokens.invalid"
        );
        change.capabilities.pop();
        change.expires_at = now;
        assert!(validate(&mut change, now).is_err());
    }

    #[tokio::test]
    async fn scoped_tokens_enforce_spam_rule_patch_permission() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (id, cookie, csrf) = owner(&state, "spam-admin", Role::ServerAdmin).await;
        let (_, read) = mint(&state, &cookie, &csrf, vec![Capability::ViewSpam]).await;
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"patch_spam_rule","arguments":{"path":{"id":"example"},"body":{"enable":false}}}});
        let (_, denied) = rpc(&state, read["secret"].as_str().unwrap(), call.clone()).await;
        assert_eq!(denied["result"]["structuredContent"]["status"], 403);
        let (_, write) = mint(&state, &cookie, &csrf, vec![Capability::ManageSpam]).await;
        let (_, allowed) = rpc(&state, write["secret"].as_str().unwrap(), call.clone()).await;
        assert_ne!(allowed["result"]["structuredContent"]["status"], 403);
        sqlx::query("UPDATE users SET role = 'observer' WHERE id = $1")
            .bind(id)
            .execute(&state.db)
            .await
            .unwrap();
        let (_, denied) = rpc(&state, write["secret"].as_str().unwrap(), call).await;
        assert_eq!(denied["result"]["structuredContent"]["status"], 403);
    }

    #[test]
    fn every_role_and_scope_intersect_at_can_and_require() {
        for role in Role::all() {
            for selected in Capability::all() {
                let op = Operator {
                    user_id: 1,
                    login: "example".into(),
                    name: "Example".into(),
                    role,
                    delegation: Some(crate::auth::Delegation {
                        token_id: 1,
                        capabilities: vec![selected],
                    }),
                    csrf_token: String::new(),
                    ip: None,
                };
                for capability in Capability::all() {
                    let allowed = capability == selected && role.allows(capability);
                    assert_eq!(op.can(capability), allowed, "{role:?} {capability:?}");
                    assert_eq!(
                        op.require(capability).is_ok(),
                        allowed,
                        "{role:?} {capability:?}"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn operator_mail_denial_quota_validation_and_scoped_grant_recheck() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (id, cookie, csrf) = owner(&state, "operator", Role::Operator).await;
        assert_eq!(
            mint(&state, &cookie, &csrf, vec![Capability::ReadMail])
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            mint(&state, &cookie, &csrf, vec![Capability::ManageSpam])
                .await
                .0,
            StatusCode::FORBIDDEN
        );
        let (status, created) = mint(
            &state,
            &cookie,
            &csrf,
            vec![Capability::ViewDirectory, Capability::ManageDirectory],
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let secret = created["secret"].as_str().unwrap();
        // Locate a mail operation from its canonical tag, without guessing a route name.
        let doc = serde_json::to_value(super::super::business_openapi()).unwrap();
        let mail_operation = doc["paths"]
            .as_object()
            .unwrap()
            .values()
            .flat_map(|item| item.as_object().unwrap().values())
            .find(|operation| {
                operation["tags"]
                    .as_array()
                    .is_some_and(|tags| tags.iter().any(|tag| tag == "mail"))
            })
            .unwrap();
        let mut path_fields = serde_json::Map::new();
        for param in mail_operation["parameters"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if param["in"] == "path" {
                path_fields.insert(param["name"].as_str().unwrap().into(), json!("example"));
            }
        }
        let (_, denied) = rpc(&state, secret, json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":mail_operation["operationId"],"arguments":{"path":path_fields}}})).await;
        assert_eq!(denied["result"]["isError"], true);
        assert_eq!(denied["result"]["structuredContent"]["status"], 403);
        let invalid = json!({"name":"Example","capabilities":["unknown"],"expires_at":Utc::now()+Duration::days(1)});
        let (_, invalid) = wire(
            &state,
            Method::POST,
            "/api/v1/tokens",
            &[
                ("cookie", &cookie),
                ("x-csrf-token", &csrf),
                ("content-type", "application/json"),
            ],
            invalid,
        )
        .await;
        assert_eq!(invalid["code"], "tokens.invalid");
        sqlx::query("INSERT INTO api_tokens (owner_id, token_hash, name, capabilities, expires_at) SELECT $1, sha256(n::text::bytea), 'quota', '[\"view-directory\"]'::jsonb, now()+interval '1 day' FROM generate_series(1,99) n")
            .bind(id).execute(&state.db).await.unwrap();
        let (status, limit) = mint(&state, &cookie, &csrf, vec![Capability::ViewDirectory]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(limit["code"], "tokens.limit");
        let (admin, _, _) = owner(&state, "admin", Role::Admin).await;
        let scoped = Operator {
            user_id: admin,
            login: "admin".into(),
            name: "Admin".into(),
            role: Role::Admin,
            delegation: Some(crate::auth::Delegation {
                token_id: created["item"]["id"].as_i64().unwrap(),
                capabilities: vec![Capability::ViewDirectory],
            }),
            csrf_token: String::new(),
            ip: None,
        };
        let mut tx = state.db.begin().await.unwrap();
        crate::auth::lock_user_grants(&mut tx).await.unwrap();
        assert!(
            crate::auth::revalidate_authority(&mut tx, &scoped, Capability::ManageUsers)
                .await
                .is_err()
        );
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn delegated_user_writes_preserve_scope_and_self_guards() {
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        let (admin, cookie, csrf) = owner(&state, "admin", Role::Admin).await;
        let (target, _, _) = owner(&state, "target", Role::Observer).await;
        let (_, full) = mint(&state, &cookie, &csrf, Capability::all()).await;
        let (_, reduced) = mint(&state, &cookie, &csrf, vec![Capability::ViewDirectory]).await;
        let write = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"update_user","arguments":{"path":{"id":target},"body":{"role":"operator","disabled":false}}}});
        let (_, denied) = rpc(&state, reduced["secret"].as_str().unwrap(), write.clone()).await;
        assert_eq!(denied["result"]["structuredContent"]["status"], 403);
        let (_, success) = rpc(&state, full["secret"].as_str().unwrap(), write).await;
        assert_eq!(success["result"]["isError"], false);
        assert_eq!(
            success["result"]["structuredContent"]["body"]["role"],
            "operator"
        );
        let (_, guarded) = rpc(&state, full["secret"].as_str().unwrap(), json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"update_user","arguments":{"path":{"id":admin},"body":{"role":"observer","disabled":false}}}})).await;
        assert_eq!(
            guarded["result"]["structuredContent"]["body"]["code"],
            "users.self_protected"
        );
        let details: serde_json::Value = sqlx::query_scalar("SELECT details FROM audit_log WHERE action='users.update' AND outcome='ok' ORDER BY id DESC LIMIT 1").fetch_one(&state.db).await.unwrap();
        assert_eq!(details["api_token_id"], full["item"]["id"]);
    }

    #[tokio::test]
    async fn binary_upload_and_download_use_native_handlers_and_safe_encoding() {
        use base64::Engine as _;
        let Some(db) = database().await else {
            return;
        };
        let state = state(db);
        // The favicon shares the singleton branding row with the branding tests.
        let _guard = crate::scratch::branding_lock(&state.db).await;
        let (_, cookie, csrf) = owner(&state, "admin", Role::Admin).await;
        let (_, created) = mint(&state, &cookie, &csrf, vec![Capability::ManageBranding]).await;
        let secret = created["secret"].as_str().unwrap();
        let image = image::DynamicImage::new_rgba8(32, 32);
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let encoded = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
        let (_, result) = rpc(&state, secret, json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"branding_favicon_put","arguments":{"body":{"base64":encoded,"media_type":"image/png"}}}})).await;
        assert_eq!(result["result"]["isError"], false);
        let (_, result) = rpc(&state, secret, json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"branding_favicon","arguments":{}}})).await;
        let body = &result["result"]["structuredContent"]["body"];
        assert_eq!(body["media_type"], "image/png");
        assert_eq!(body["encoding"], "base64");
        assert_eq!(body["untrusted"], true);
        let png = base64::engine::general_purpose::STANDARD
            .decode(body["data"].as_str().unwrap())
            .unwrap();
        assert!(image::load_from_memory(&png).is_ok());
        let details: serde_json::Value = sqlx::query_scalar("SELECT details FROM audit_log WHERE action='branding.favicon.update' ORDER BY id DESC LIMIT 1").fetch_one(&state.db).await.unwrap();
        assert_eq!(details["api_token_id"], created["item"]["id"]);
    }
}
