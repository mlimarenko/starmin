//! Application-owned operator grants, distinct from the Stalwart directory.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, LOCAL_ISSUER, Operator, Role};
use crate::error::{AppError, AppResult};

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/users", get(users))
        .route("/users/{id}", axum::routing::patch(update_user))
}

#[derive(OpenApi)]
#[openapi(
    paths(users, update_user),
    components(schemas(User, Users, RoleDefinition, UpdateUser))
)]
pub(crate) struct Api;

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct User {
    pub(crate) id: i64,
    /// Identity coordinates are available only through the administrator users API.
    pub(crate) issuer: String,
    pub(crate) subject: String,
    pub(crate) login: String,
    pub(crate) name: String,
    pub(crate) role: Role,
    pub(crate) disabled: bool,
    /// Recovery identities have a permanent administrator grant.
    pub(crate) recovery: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Users {
    pub(crate) items: Vec<User>,
    /// Server-generated catalogue, not an independent client-side role list.
    pub(crate) roles: Vec<RoleDefinition>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct RoleDefinition {
    pub(crate) role: Role,
    pub(crate) capabilities: Vec<Capability>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateUser {
    pub(crate) role: Role,
    pub(crate) disabled: bool,
}

#[derive(sqlx::FromRow)]
struct UserRow {
    id: i64,
    login: String,
    display_name: String,
    role: String,
    disabled: bool,
    issuer: String,
    subject: String,
}

impl UserRow {
    fn dto(self) -> AppResult<User> {
        Ok(User {
            id: self.id,
            login: self.login,
            name: self.display_name,
            role: Role::parse(&self.role)
                .ok_or_else(|| AppError::internal("invalid stored role"))?,
            disabled: self.disabled,
            recovery: self.issuer == LOCAL_ISSUER,
            issuer: self.issuer,
            subject: self.subject,
        })
    }
}

#[utoipa::path(get, path = "/api/v1/users", tag = "users", responses((status = 200, body = Users), (status = 403)))]
pub(crate) async fn users(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<Users>> {
    op.require(Capability::ManageUsers)?;
    let result = audit::run(&state.db, &op, "users.list", "users", json!({}), async {
        let rows: Vec<UserRow> = sqlx::query_as(
            "SELECT id, login, display_name, role, disabled, issuer, subject FROM users ORDER BY login, id",
        )
        .fetch_all(&state.db)
        .await?;
        Ok(Users {
            items: rows
                .into_iter()
                .map(UserRow::dto)
                .collect::<AppResult<_>>()?,
            roles: Role::all().map(|role| RoleDefinition { role, capabilities: role.capabilities() }).collect(),
        })
    })
    .await?;
    Ok(Json(result))
}

fn guard_change(
    actor: i64,
    target: &User,
    change: &UpdateUser,
    enabled_admins: i64,
) -> AppResult<()> {
    if target.recovery {
        return Err(AppError::invalid(
            "users.recovery_protected",
            "the local recovery administrator cannot be changed",
        ));
    }
    if actor == target.id && (change.role != Role::Admin || change.disabled) {
        return Err(AppError::invalid(
            "users.self_protected",
            "you cannot demote or disable your own account",
        ));
    }
    if target.role == Role::Admin
        && !target.disabled
        && (change.role != Role::Admin || change.disabled)
        && enabled_admins <= 1
    {
        return Err(AppError::invalid(
            "users.last_admin",
            "at least one enabled administrator must remain",
        ));
    }
    Ok(())
}

#[utoipa::path(patch, path = "/api/v1/users/{id}", tag = "users", params(("id" = i64, Path)), request_body = UpdateUser,
    responses((status = 200, body = User), (status = 400), (status = 403), (status = 404)))]
pub(crate) async fn update_user(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<i64>,
    Json(change): Json<UpdateUser>,
) -> AppResult<Json<User>> {
    op.require(Capability::ManageUsers)?;
    let user = audit::run(&state.db, &op, "users.update", &id.to_string(), json!({"role":change.role, "disabled":change.disabled}), async {
        let mut tx = state.db.begin().await?;
        // Lock a stable singleton, not just the target: different targets must serialize too.
        crate::auth::lock_user_grants(&mut tx).await?;
        // An earlier concurrent update may have revoked the request's extracted grant.
        crate::auth::revalidate_authority(&mut tx, &op, Capability::ManageUsers).await?;
        let target: UserRow = sqlx::query_as("SELECT id, login, display_name, role, disabled, issuer, subject FROM users WHERE id = $1 FOR UPDATE").bind(id).fetch_optional(&mut *tx).await?.ok_or(AppError::NotFound("user"))?;
        let enabled_admins: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE role = 'admin' AND NOT disabled").fetch_one(&mut *tx).await?;
        guard_change(op.user_id, &target.dto()?, &change, enabled_admins)?;
        let updated: UserRow = sqlx::query_as("UPDATE users SET role = $2, disabled = $3 WHERE id = $1 RETURNING id, login, display_name, role, disabled, issuer, subject").bind(id).bind(change.role.as_str()).bind(change.disabled).fetch_one(&mut *tx).await?;
        let dto = updated.dto()?;
        tx.commit().await?;
        Ok(dto)
    }).await?;
    Ok(Json(user))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> User {
        User {
            id: 2,
            issuer: "https://idp.example.com".into(),
            subject: "admin".into(),
            login: "admin".into(),
            name: "Admin".into(),
            role: Role::Admin,
            disabled: false,
            recovery: false,
        }
    }

    #[test]
    fn recovery_self_and_last_administrator_guards() {
        let mut target = user();
        let change = UpdateUser {
            role: Role::Observer,
            disabled: false,
        };
        assert_eq!(
            guard_change(2, &target, &change, 2).unwrap_err().code(),
            "users.self_protected"
        );
        assert_eq!(
            guard_change(1, &target, &change, 1).unwrap_err().code(),
            "users.last_admin"
        );
        assert!(guard_change(1, &target, &change, 2).is_ok());
        assert_eq!(
            guard_change(
                2,
                &target,
                &UpdateUser {
                    role: Role::Admin,
                    disabled: true
                },
                2
            )
            .unwrap_err()
            .code(),
            "users.self_protected"
        );
        target.recovery = true;
        assert_eq!(
            guard_change(1, &target, &change, 2).unwrap_err().code(),
            "users.recovery_protected"
        );
        target.recovery = false;
        target.disabled = true;
        assert!(guard_change(1, &target, &change, 1).is_ok());
    }
}

#[cfg(test)]
mod database_tests {
    use super::*;
    use crate::auth::{self, SESSION_COOKIE, sso::Identity};
    use axum::body::{Body, to_bytes};
    use axum::http::{Method, Request, StatusCode};
    use axum_extra::extract::cookie::CookieJar;
    use sqlx::PgPool;
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use tower::ServiceExt as _;

    /// Each test owns a schema in the disposable database, including its grant lock.
    async fn database(legacy: bool) -> Option<PgPool> {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("STARMIN_TEST_REQUIRE_DB").as_deref() != Ok("1"),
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
        let suffix: String = auth::random_token()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let schema = format!("roles_{suffix}").to_lowercase();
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
        for migration in [
            include_str!("../../migrations/0001_init.sql"),
            include_str!("../../migrations/0002_metrics_samples.sql"),
            include_str!("../../migrations/0003_sso_binding.sql"),
            include_str!("../../migrations/0004_branding.sql"),
        ] {
            sqlx::raw_sql(migration).execute(&db).await.unwrap();
        }
        if legacy {
            sqlx::query("INSERT INTO sessions (token_hash, subject, login, display_name, roles, csrf_token, expires_at) VALUES ($1, 'sso:same', 'old', 'Old', ARRAY['admin'], 'old', now() + interval '1 hour')")
                .bind(vec![1u8; 32]).execute(&db).await.unwrap();
        }
        sqlx::raw_sql(include_str!("../../migrations/0005_users.sql"))
            .execute(&db)
            .await
            .unwrap();
        Some(db)
    }

    fn state(db: PgPool) -> Arc<AdminState> {
        let settings: crate::config::Settings = config::Config::builder()
            .add_source(config::File::from_str(
                include_str!("../../config/default.toml"),
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        let mut settings = settings;
        settings.stalwart.password_file = "/dev/null".into();
        settings.server.admin.static_dir = None;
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

    fn identity(issuer: &str, subject: &str) -> Identity {
        Identity {
            issuer: issuer.into(),
            subject: subject.into(),
            login: "same-login".into(),
            name: "Example".into(),
        }
    }

    async fn user(db: &PgPool, subject: &str, role: Role) -> i64 {
        let id = auth::admit_sso(db, &identity("https://idp.example.com/", subject))
            .await
            .unwrap();
        sqlx::query("UPDATE users SET role = $2 WHERE id = $1")
            .bind(id)
            .bind(role.as_str())
            .execute(db)
            .await
            .unwrap();
        id
    }

    async fn session(state: &AdminState, id: i64) -> (String, String) {
        let jar = auth::start_session(state, CookieJar::new(), id)
            .await
            .unwrap();
        let cookie = jar.get(SESSION_COOKIE).unwrap();
        let csrf: String = sqlx::query_scalar(
            "SELECT csrf_token FROM sessions WHERE user_id = $1 ORDER BY created_at DESC LIMIT 1",
        )
        .bind(id)
        .fetch_one(&state.db)
        .await
        .unwrap();
        (format!("{SESSION_COOKIE}={}", cookie.value()), csrf)
    }

    async fn request(
        state: Arc<AdminState>,
        method: Method,
        path: &str,
        cookie: &str,
        csrf: Option<&str>,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let mut request = Request::builder()
            .header(
                "host",
                state.settings.server.admin.public_origin.authority(),
            )
            .header(
                "origin",
                state
                    .settings
                    .server
                    .admin
                    .public_origin
                    .origin()
                    .ascii_serialization(),
            )
            .method(method)
            .uri(path)
            .header("cookie", cookie)
            .header("content-type", "application/json");
        if let Some(csrf) = csrf {
            request = request.header(auth::CSRF_HEADER, csrf);
        }
        let response = crate::app::router(state)
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    fn operator(id: i64) -> Operator {
        Operator {
            delegation: None,
            user_id: id,
            login: "admin".into(),
            name: "Admin".into(),
            role: Role::Admin,
            csrf_token: String::new(),
            ip: None,
        }
    }

    #[tokio::test]
    async fn migration_invalidates_legacy_sessions_without_inferring_identities() {
        let Some(db) = database(true).await else {
            return;
        };
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM sessions")
                .fetch_one(&db)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM users")
                .fetch_one(&db)
                .await
                .unwrap(),
            0
        );
        let columns: Vec<String> = sqlx::query_scalar("SELECT column_name FROM information_schema.columns WHERE table_schema = current_schema() AND table_name = 'sessions'").fetch_all(&db).await.unwrap();
        assert!(columns.contains(&"user_id".to_owned()));
        for snapshot in ["roles", "subject", "login", "display_name"] {
            assert!(!columns.contains(&snapshot.to_owned()));
        }
    }

    #[tokio::test]
    async fn observer_default_persistent_relogin_issuer_isolation_and_disabled_reentry() {
        let Some(db) = database(false).await else {
            return;
        };
        let first = identity("https://idp.example.com/one", "same");
        let id = auth::admit_sso(&db, &first).await.unwrap();
        let role: String = sqlx::query_scalar("SELECT role FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(role, "observer");
        sqlx::query("UPDATE users SET role = 'operator' WHERE id = $1")
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(auth::admit_sso(&db, &first).await.unwrap(), id);
        let role: String = sqlx::query_scalar("SELECT role FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(role, "operator");
        assert_ne!(
            auth::admit_sso(&db, &identity("https://idp.example.com/two", "same"))
                .await
                .unwrap(),
            id
        );
        assert_ne!(
            auth::reconcile_local_admin(&db, Some("same"))
                .await
                .unwrap(),
            Some(id)
        );
        sqlx::query("UPDATE users SET disabled = true WHERE id = $1")
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(
            auth::admit_sso(&db, &first).await.unwrap_err().code(),
            "auth.forbidden"
        );
    }

    #[tokio::test]
    async fn existing_cookie_reads_current_grant_and_disabled_status() {
        let Some(db) = database(false).await else {
            return;
        };
        let id = user(&db, "revoked", Role::Admin).await;
        let state = state(db);
        let (cookie, _) = session(&state, id).await;
        assert_eq!(
            request(
                state.clone(),
                Method::GET,
                "/api/v1/users",
                &cookie,
                None,
                json!(null)
            )
            .await
            .0,
            StatusCode::OK
        );
        sqlx::query("UPDATE users SET role = 'observer' WHERE id = $1")
            .bind(id)
            .execute(&state.db)
            .await
            .unwrap();
        let (status, me) = request(
            state.clone(),
            Method::GET,
            "/api/v1/auth/me",
            &cookie,
            None,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(me["role"], "observer");
        assert_eq!(me["can_manage_users"], false);
        assert!(
            me.get("issuer").is_none() && me.get("subject").is_none() && me.get("roles").is_none()
        );
        assert_eq!(
            request(
                state.clone(),
                Method::GET,
                "/api/v1/users",
                &cookie,
                None,
                json!(null)
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
        sqlx::query("UPDATE users SET disabled = true WHERE id = $1")
            .bind(id)
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            request(
                state.clone(),
                Method::GET,
                "/api/v1/auth/me",
                &cookie,
                None,
                json!(null)
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED
        );
        assert!(
            auth::start_session(&state, CookieJar::new(), id)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn all_non_admin_roles_are_denied_users_api_and_admin_requires_csrf_and_is_audited() {
        let Some(db) = database(false).await else {
            return;
        };
        let target = user(&db, "target", Role::Observer).await;
        let state = state(db);
        let path = format!("/api/v1/users/{target}");
        let body = json!({"role":"operator", "disabled":false});
        for role in Role::all() {
            let id = user(&state.db, role.as_str(), role).await;
            let (cookie, csrf) = session(&state, id).await;
            let (status, _) = request(
                state.clone(),
                Method::GET,
                "/api/v1/users",
                &cookie,
                None,
                json!(null),
            )
            .await;
            assert_eq!(
                status,
                if role == Role::Admin {
                    StatusCode::OK
                } else {
                    StatusCode::FORBIDDEN
                }
            );
            let (status, _) = request(
                state.clone(),
                Method::PATCH,
                &path,
                &cookie,
                Some(&csrf),
                body.clone(),
            )
            .await;
            assert_eq!(
                status,
                if role == Role::Admin {
                    StatusCode::OK
                } else {
                    StatusCode::FORBIDDEN
                }
            );
            if role == Role::Admin {
                for csrf in [None, Some("wrong")] {
                    assert_eq!(
                        request(
                            state.clone(),
                            Method::PATCH,
                            &path,
                            &cookie,
                            csrf,
                            body.clone()
                        )
                        .await
                        .0,
                        StatusCode::FORBIDDEN
                    );
                }
            }
        }
        let actions: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_log WHERE action = 'users.update' AND outcome = 'ok'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(actions, 1);
    }

    #[tokio::test]
    async fn concurrent_admin_demotions_serialize_and_revalidate_actor() {
        concurrent_grant_changes(false).await;
    }

    #[tokio::test]
    async fn concurrent_admin_disables_serialize_and_revalidate_actor() {
        concurrent_grant_changes(true).await;
    }

    async fn concurrent_grant_changes(disabled: bool) {
        let Some(db) = database(false).await else {
            return;
        };
        let first = user(&db, "first", Role::Admin).await;
        let second = user(&db, "second", Role::Admin).await;
        let state = state(db);
        let (a, b) = tokio::join!(
            update_user(
                State(state.clone()),
                operator(first),
                Path(second),
                Json(UpdateUser {
                    role: if disabled {
                        Role::Admin
                    } else {
                        Role::Observer
                    },
                    disabled
                })
            ),
            update_user(
                State(state.clone()),
                operator(second),
                Path(first),
                Json(UpdateUser {
                    role: if disabled {
                        Role::Admin
                    } else {
                        Role::Observer
                    },
                    disabled
                })
            )
        );
        assert_ne!(
            a.is_ok(),
            b.is_ok(),
            "exactly one concurrent grant change succeeds"
        );
        assert_eq!(a.err().or(b.err()).unwrap().code(), "auth.forbidden");
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM users WHERE role = 'admin' AND NOT disabled"
            )
            .fetch_one(&state.db)
            .await
            .unwrap(),
            1
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM audit_log WHERE action = 'users.update'"
            )
            .fetch_one(&state.db)
            .await
            .unwrap(),
            2
        );
    }

    #[tokio::test]
    async fn forbidden_read_routes_never_reach_mail_or_administration() {
        let Some(db) = database(false).await else {
            return;
        };
        let state = state(db);
        let paths = [
            ("/accounts/example/mailboxes", Capability::ReadMail),
            ("/accounts/example/messages", Capability::ReadMail),
            ("/accounts/example/messages/message", Capability::ReadMail),
            (
                "/accounts/example/messages/message/raw",
                Capability::ReadMail,
            ),
            ("/accounts/example/attachments/blob", Capability::ReadMail),
            ("/queue", Capability::ViewQueue),
            ("/queue/facets?column=sender", Capability::ViewQueue),
            ("/queue/example", Capability::ViewQueue),
            ("/tasks", Capability::ViewServer),
            ("/tasks/index", Capability::ViewServer),
            ("/tasks/reports", Capability::ViewServer),
            ("/accounts/example/rules", Capability::ViewRules),
            ("/audit", Capability::ViewAudit),
            ("/audit/facets?column=actor", Capability::ViewAudit),
            ("/branding/settings", Capability::ManageBranding),
            ("/spam/settings", Capability::ViewSpam),
            ("/spam/rules", Capability::ViewSpam),
            ("/spam/tags", Capability::ViewSpam),
            ("/spam/dnsbl", Capability::ViewSpam),
            ("/spam/file-extensions", Capability::ViewSpam),
            ("/spam/classifier", Capability::ViewSpam),
            ("/spam/pyzor", Capability::ViewSpam),
            ("/spam/llm", Capability::ViewSpam),
        ];
        for role in Role::all() {
            let id = user(&state.db, role.as_str(), role).await;
            let (cookie, _) = session(&state, id).await;
            for (path, capability) in paths {
                let cleanup_metadata =
                    path == "/accounts/example/mailboxes" && role.allows(Capability::ManageMail);
                if !role.allows(capability) && !cleanup_metadata {
                    let (status, body) = request(
                        state.clone(),
                        Method::GET,
                        &format!("/api/v1{path}"),
                        &cookie,
                        None,
                        json!(null),
                    )
                    .await;
                    assert_eq!(status, StatusCode::FORBIDDEN, "{role:?} {path}");
                    assert_eq!(body["code"], "auth.forbidden", "{role:?} {path}");
                }
            }
        }
    }

    #[tokio::test]
    async fn spam_rule_patch_requires_manage_spam_and_csrf() {
        let Some(db) = database(false).await else {
            return;
        };
        let state = state(db);
        for role in Role::all() {
            let id = user(&state.db, role.as_str(), role).await;
            let (cookie, csrf) = session(&state, id).await;
            let (status, body) = request(
                state.clone(),
                Method::PATCH,
                "/api/v1/spam/rules/example",
                &cookie,
                Some(&csrf),
                json!({"enable": false}),
            )
            .await;
            if role.allows(Capability::ManageSpam) {
                assert_ne!(status, StatusCode::FORBIDDEN, "{role:?}");
                for invalid in [
                    json!({"name": "READONLY"}),
                    json!({"enable": null}),
                    json!({"priority": null}),
                    json!({"description": ""}),
                    json!({}),
                ] {
                    let (status, body) = request(
                        state.clone(),
                        Method::PATCH,
                        "/api/v1/spam/rules/example",
                        &cookie,
                        Some(&csrf),
                        invalid,
                    )
                    .await;
                    assert_eq!(status, StatusCode::BAD_REQUEST);
                    assert!(body["code"].as_str().unwrap().starts_with("spam.patch_"));
                }
                let (status, _) = request(
                    state.clone(),
                    Method::PATCH,
                    "/api/v1/spam/rules/example",
                    &cookie,
                    None,
                    json!({"enable": false}),
                )
                .await;
                assert_eq!(status, StatusCode::FORBIDDEN);
            } else {
                assert_eq!(status, StatusCode::FORBIDDEN, "{role:?}");
                assert_eq!(body["code"], "auth.forbidden");
            }
        }
    }

    #[tokio::test]
    async fn rotating_recovery_configuration_revokes_the_obsolete_identity_cookie() {
        let Some(db) = database(false).await else {
            return;
        };
        let old = auth::reconcile_local_admin(&db, Some("recovery-a"))
            .await
            .unwrap()
            .unwrap();
        let support = user(&db, "support", Role::MailSupport).await;
        let state = state(db);
        let (cookie, _) = session(&state, old).await;
        let (support_cookie, _) = session(&state, support).await;
        let current = auth::reconcile_local_admin(&state.db, Some("recovery-b"))
            .await
            .unwrap()
            .unwrap();
        let (status, _) = request(
            state.clone(),
            Method::GET,
            "/api/v1/auth/me",
            &cookie,
            None,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM sessions WHERE user_id = $1")
                .bind(old)
                .fetch_one(&state.db)
                .await
                .unwrap(),
            0
        );
        let (current_cookie, _) = session(&state, current).await;
        assert_eq!(
            auth::reconcile_local_admin(&state.db, Some("recovery-b"))
                .await
                .unwrap(),
            Some(current)
        );
        let (status, _) = request(
            state.clone(),
            Method::GET,
            "/api/v1/auth/me",
            &current_cookie,
            None,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            auth::reconcile_local_admin(&state.db, None).await.unwrap(),
            None
        );
        let (status, _) = request(
            state.clone(),
            Method::GET,
            "/api/v1/auth/me",
            &current_cookie,
            None,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, me) = request(
            state.clone(),
            Method::GET,
            "/api/v1/auth/me",
            &support_cookie,
            None,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(me["role"], "mail-support");
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM users WHERE issuer = $1")
                .bind(auth::LOCAL_ISSUER)
                .fetch_one(&state.db)
                .await
                .unwrap(),
            0
        );
        assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM audit_log WHERE action = 'auth.recovery.reconcile' AND outcome = 'ok'").fetch_one(&state.db).await.unwrap(), 4);
        let retired: Vec<serde_json::Value> = sqlx::query_scalar("SELECT details->'retired_subjects' FROM audit_log WHERE action = 'auth.recovery.reconcile' ORDER BY id").fetch_all(&state.db).await.unwrap();
        assert_eq!(
            retired,
            [
                json!([]),
                json!(["recovery-a"]),
                json!([]),
                json!(["recovery-b"])
            ]
        );
    }

    #[tokio::test]
    async fn retired_recovery_actor_cannot_apply_a_previously_extracted_grant() {
        let Some(db) = database(false).await else {
            return;
        };
        let old = auth::reconcile_local_admin(&db, Some("recovery"))
            .await
            .unwrap()
            .unwrap();
        let target = user(&db, "support", Role::MailSupport).await;
        let extracted_actor = operator(old);
        auth::reconcile_local_admin(&db, None).await.unwrap();
        let state = state(db);
        let error = update_user(
            State(state.clone()),
            extracted_actor,
            Path(target),
            Json(UpdateUser {
                role: Role::Admin,
                disabled: false,
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code(), "auth.forbidden");
        let role: String = sqlx::query_scalar("SELECT role FROM users WHERE id = $1")
            .bind(target)
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(role, "mail-support");
    }

    #[tokio::test]
    async fn logout_requires_csrf_is_audited_and_revokes_the_cookie() {
        let Some(db) = database(false).await else {
            return;
        };
        let id = user(&db, "logout", Role::Observer).await;
        let state = state(db);
        let (cookie, csrf) = session(&state, id).await;
        let (status, _) = request(
            state.clone(),
            Method::POST,
            "/api/v1/auth/logout",
            &cookie,
            None,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = request(
            state.clone(),
            Method::GET,
            "/api/v1/auth/me",
            &cookie,
            None,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = request(
            state.clone(),
            Method::POST,
            "/api/v1/auth/logout",
            &cookie,
            Some(&csrf),
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _) = request(
            state.clone(),
            Method::GET,
            "/api/v1/auth/me",
            &cookie,
            None,
            json!(null),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM audit_log WHERE action = 'auth.logout' AND outcome = 'ok'"
            )
            .fetch_one(&state.db)
            .await
            .unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn recovery_and_self_guards_are_enforced_and_audited() {
        let Some(db) = database(false).await else {
            return;
        };
        let recovery = auth::reconcile_local_admin(&db, Some("recovery"))
            .await
            .unwrap()
            .unwrap();
        let id = user(&db, "admin", Role::Admin).await;
        let state = state(db);
        for (target, role, disabled, code) in [
            (id, Role::Observer, false, "users.self_protected"),
            (id, Role::Admin, true, "users.self_protected"),
            (recovery, Role::Observer, false, "users.recovery_protected"),
            (recovery, Role::Admin, true, "users.recovery_protected"),
        ] {
            let error = update_user(
                State(state.clone()),
                operator(id),
                Path(target),
                Json(UpdateUser { role, disabled }),
            )
            .await
            .unwrap_err();
            assert_eq!(error.code(), code);
        }
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM audit_log WHERE action = 'users.update' AND outcome = 'error'"
            )
            .fetch_one(&state.db)
            .await
            .unwrap(),
            4
        );
        assert_eq!(
            auth::reconcile_local_admin(&state.db, Some("recovery"))
                .await
                .unwrap(),
            Some(recovery)
        );
    }
}
