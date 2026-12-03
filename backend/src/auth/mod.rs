//! Panel operators: roles, sessions, permission checks.
//!
//! A session is a random token in an HttpOnly cookie; the database keeps only its SHA-256.
//! Browser-session changes require `X-CSRF-Token`; scoped API credentials prove possession.
//!
pub(crate) mod api_token;
pub(crate) mod local;
pub(crate) mod sso;
pub(crate) mod token_store;
pub(crate) mod user;

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64::Engine as _;
use chrono::{Duration, Utc};
use rand::Rng as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use utoipa::ToSchema;

use crate::app::AdminState;
use crate::error::{AppError, AppResult};

pub(crate) const SESSION_COOKIE: &str = "__Host-starmin_session";
/// Host-bound, per-flow cookies prevent sibling-domain injection and concurrent-tab conflicts.
pub(crate) const SSO_BINDING_COOKIE: &str = "__Host-starmin_sso_binding_";
pub(crate) const CSRF_HEADER: &str = "x-csrf-token";

/// One application-owned grant per persistent identity. SSO groups only admit sign-in.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Role {
    Observer,
    Operator,
    MailSupport,
    ServerAdmin,
    Admin,
}

/// What an operator may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Capability {
    ViewDirectory,
    ManageDirectory,
    ReadMail,
    /// Move messages to trash and permanently clear trash, without granting body reads.
    ManageMail,
    ViewAudit,
    /// Read metrics aggregates; not secret, so every role may.
    ViewMetrics,
    ViewSpam,
    ManageSpam,
    /// Read and change the panel's own branding document (name, colours, favicon).
    ManageBranding,
    ViewQueue,
    ManageQueue,
    ViewRules,
    ManageRules,
    ManageUsers,
    /// Native server configuration is restricted to full administrators.
    ViewServer,
    ManageServer,
    RunServerActions,
    RunDiagnostics,
}

impl Capability {
    /// The schema derives its enum values from the same declaration as the wire format.
    pub(crate) fn all() -> Vec<Self> {
        let schema = serde_json::to_value(<Self as utoipa::PartialSchema>::schema())
            .expect("capability schema is serializable");
        serde_json::from_value(schema["enum"].clone()).expect("capability enum schema")
    }
}

/// Canonical capability matrix; API enforcement and `/auth/me` both consume it.
const ROLE_CAPABILITIES: &[(Role, &[Capability])] = &[
    (
        Role::Observer,
        &[
            Capability::ViewDirectory,
            Capability::ViewMetrics,
            Capability::ViewQueue,
            Capability::ViewRules,
            Capability::ViewSpam,
        ],
    ),
    (
        Role::Operator,
        &[
            Capability::ViewDirectory,
            Capability::ManageDirectory,
            Capability::ManageMail,
            Capability::ViewMetrics,
            Capability::ViewQueue,
            Capability::ManageQueue,
            Capability::ViewRules,
            Capability::ManageRules,
            Capability::ViewSpam,
        ],
    ),
    (
        Role::MailSupport,
        &[
            Capability::ViewDirectory,
            Capability::ReadMail,
            Capability::ViewMetrics,
        ],
    ),
    (
        Role::ServerAdmin,
        &[
            Capability::ViewDirectory,
            Capability::ViewMetrics,
            Capability::ViewQueue,
            Capability::ViewRules,
            Capability::ViewSpam,
            Capability::ManageSpam,
        ],
    ),
    (
        Role::Admin,
        &[
            Capability::ViewDirectory,
            Capability::ManageDirectory,
            Capability::ReadMail,
            Capability::ViewAudit,
            Capability::ManageMail,
            Capability::ViewMetrics,
            Capability::ViewSpam,
            Capability::ManageSpam,
            Capability::ManageBranding,
            Capability::ViewQueue,
            Capability::ManageQueue,
            Capability::ViewRules,
            Capability::ManageRules,
            Capability::ManageUsers,
            Capability::ViewServer,
            Capability::ManageServer,
            Capability::RunServerActions,
            Capability::RunDiagnostics,
        ],
    ),
];

impl Role {
    pub(crate) fn capabilities(self) -> Vec<Capability> {
        Capability::all()
            .into_iter()
            .filter(|capability| self.allows(*capability))
            .collect()
    }

    pub(crate) fn allows(self, cap: Capability) -> bool {
        ROLE_CAPABILITIES
            .iter()
            .any(|(role, caps)| *role == self && caps.contains(&cap))
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Operator => "operator",
            Role::Observer => "observer",
            Role::MailSupport => "mail-support",
            Role::ServerAdmin => "server-admin",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        Self::all().find(|r| r.as_str() == s)
    }

    pub(crate) fn all() -> impl Iterator<Item = Self> {
        ROLE_CAPABILITIES.iter().map(|(role, _)| *role)
    }
}

pub(crate) const LOCAL_ISSUER: &str = "urn:starmin:local";

/// Serialize every grant writer, including recovery configuration changes.
pub(crate) async fn lock_user_grants(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> AppResult<()> {
    sqlx::query("SELECT id FROM user_grant_lock WHERE id = 1 FOR UPDATE")
        .fetch_one(&mut **tx)
        .await?;
    Ok(())
}

/// Keep only the configured recovery identity; obsolete identities lose their sessions.
pub(crate) async fn reconcile_local_admin(
    db: &sqlx::PgPool,
    login: Option<&str>,
) -> AppResult<Option<i64>> {
    let mut tx = db.begin().await?;
    lock_user_grants(&mut tx).await?;
    let retired: Vec<String> = sqlx::query_scalar(
        "SELECT subject FROM users WHERE issuer = $1 AND subject IS DISTINCT FROM $2 ORDER BY subject",
    )
    .bind(LOCAL_ISSUER)
    .bind(login)
    .fetch_all(&mut *tx)
    .await?;
    let actor_name = login.unwrap_or("system");
    let actor = Operator {
        user_id: 0,
        login: actor_name.to_owned(),
        name: actor_name.to_owned(),
        role: Role::Admin,
        delegation: None,
        csrf_token: String::new(),
        ip: None,
    };
    crate::audit::run(
        db,
        &actor,
        "auth.recovery.reconcile",
        LOCAL_ISSUER,
        serde_json::json!({"configured_login": login, "retired_subjects": retired}),
        async {
            // Session and API-token foreign keys cascade, retiring both kinds of credential.
            sqlx::query("DELETE FROM users WHERE issuer = $1 AND subject IS DISTINCT FROM $2")
                .bind(LOCAL_ISSUER)
                .bind(login)
                .execute(&mut *tx)
                .await?;
            let current = if let Some(login) = login {
                Some(sqlx::query_scalar("INSERT INTO users (issuer, subject, login, display_name, role) VALUES ($1, $2, $2, $2, 'admin') ON CONFLICT (issuer, subject) DO UPDATE SET login = EXCLUDED.login RETURNING id")
                    .bind(LOCAL_ISSUER).bind(login).fetch_one(&mut *tx).await?)
            } else {
                None
            };
            tx.commit().await?;
            Ok(current)
        },
    )
    .await
}

/// Refresh profile only; re-entry must never replace an application-owned grant.
pub(crate) async fn admit_sso(db: &sqlx::PgPool, identity: &sso::Identity) -> AppResult<i64> {
    let row: (i64, bool) = sqlx::query_as("INSERT INTO users (issuer, subject, login, display_name) VALUES ($1, $2, $3, $4) ON CONFLICT (issuer, subject) DO UPDATE SET login = EXCLUDED.login, display_name = EXCLUDED.display_name RETURNING id, disabled")
        .bind(&identity.issuer).bind(&identity.subject).bind(&identity.login).bind(&identity.name).fetch_one(db).await?;
    if row.1 {
        return Err(AppError::Forbidden);
    }
    Ok(row.0)
}

/// Signed-in operator, extracted from the session cookie.
#[derive(Debug, Clone)]
pub(crate) struct Operator {
    pub(crate) user_id: i64,
    pub(crate) login: String,
    pub(crate) name: String,
    pub(crate) role: Role,
    pub(crate) delegation: Option<Delegation>,
    pub(crate) csrf_token: String,
    pub(crate) ip: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Delegation {
    pub(crate) token_id: i64,
    pub(crate) capabilities: Vec<Capability>,
}

impl Operator {
    pub(crate) fn can(&self, cap: Capability) -> bool {
        self.role.allows(cap)
            && self
                .delegation
                .as_ref()
                .is_none_or(|token| token.capabilities.contains(&cap))
    }

    pub(crate) fn require(&self, cap: Capability) -> AppResult<()> {
        if self.can(cap) {
            Ok(())
        } else {
            Err(AppError::Forbidden)
        }
    }
}

/// Recheck a delegated authority under the grant-writer lock, without widening its scope.
pub(crate) async fn revalidate_authority(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    op: &Operator,
    cap: Capability,
) -> AppResult<()> {
    op.require(cap)?;
    let current: Option<(String, bool)> =
        sqlx::query_as("SELECT role, disabled FROM users WHERE id = $1")
            .bind(op.user_id)
            .fetch_optional(&mut **tx)
            .await?;
    if !current.is_some_and(|(role, disabled)| {
        !disabled && Role::parse(&role).is_some_and(|role| role.allows(cap))
    }) {
        return Err(AppError::Forbidden);
    }
    if let Some(token) = &op.delegation {
        let scopes: Option<sqlx::types::Json<Vec<Capability>>> = sqlx::query_scalar("SELECT capabilities FROM api_tokens WHERE id = $1 AND owner_id = $2 AND revoked_at IS NULL AND expires_at > clock_timestamp()")
            .bind(token.token_id).bind(op.user_id).fetch_optional(&mut **tx).await?;
        if !scopes.is_some_and(|scopes| scopes.contains(&cap)) {
            return Err(AppError::Forbidden);
        }
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    user_id: i64,
    login: String,
    display_name: String,
    role: String,
    csrf_token: String,
}

impl FromRequestParts<Arc<AdminState>> for Operator {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AdminState>,
    ) -> Result<Self, Self::Rejection> {
        if let Some(operator) = api_token::verified_operator(parts) {
            return Ok(operator);
        }
        // An unverified Authorization header must never fall back to a browser cookie.
        if parts
            .headers
            .contains_key(axum::http::header::AUTHORIZATION)
        {
            return Err(AppError::Unauthorized);
        }
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar
            .get(SESSION_COOKIE)
            .map(|c| c.value().to_owned())
            .ok_or(AppError::Unauthorized)?;
        let row: SessionRow = sqlx::query_as(
            "SELECT u.id AS user_id, u.login, u.display_name, u.role, s.csrf_token FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = $1 AND s.expires_at > now() AND NOT u.disabled",
        )
        .bind(token_hash(&token))
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::Unauthorized)?;
        if !matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS) {
            let sent = parts.headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok());
            if sent != Some(row.csrf_token.as_str()) {
                return Err(AppError::Forbidden);
            }
        }
        Ok(Operator {
            user_id: row.user_id,
            login: row.login,
            name: row.display_name,
            role: Role::parse(&row.role).ok_or(AppError::Unauthorized)?,
            delegation: None,
            csrf_token: row.csrf_token,
            ip: client_ip(
                parts
                    .extensions
                    .get::<ConnectInfo<SocketAddr>>()
                    .map(|c| c.0),
                &parts.headers,
                state,
            )
            .map(|ip| ip.to_string()),
        })
    }
}

/// Client IP: the peer address or, when the peer is a trusted proxy, `X-Forwarded-For`.
pub(crate) fn client_ip(
    peer: Option<SocketAddr>,
    headers: &HeaderMap,
    state: &AdminState,
) -> Option<IpAddr> {
    let peer = peer?.ip();
    if state.settings.server.admin.trusted_proxies.contains(&peer) {
        return forwarded_for(headers).or(Some(peer));
    }
    Some(peer)
}

fn forwarded_for(headers: &HeaderMap) -> Option<IpAddr> {
    headers
        .get("x-forwarded-for")?
        .to_str()
        .ok()?
        .rsplit(',')
        .next()?
        .trim()
        .parse()
        .ok()
}

pub(crate) fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Open a session: database row and cookie.
pub(crate) async fn start_session(
    state: &AdminState,
    jar: CookieJar,
    user_id: i64,
) -> AppResult<CookieJar> {
    let token = random_token();
    let ttl = state.settings.auth.session_ttl_seconds;
    let inserted = sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, csrf_token, expires_at) SELECT $1, id, $3, $4 FROM users WHERE id = $2 AND NOT disabled",
    )
    .bind(token_hash(&token))
    .bind(user_id)
    .bind(random_token())
    .bind(Utc::now() + Duration::seconds(ttl))
    .execute(&state.db)
    .await?
    .rows_affected();
    if inserted != 1 {
        return Err(AppError::Unauthorized);
    }
    sqlx::query("DELETE FROM sessions WHERE expires_at < now()")
        .execute(&state.db)
        .await?;
    Ok(jar.add(session_cookie(token, ttl)))
}

pub(crate) async fn end_session(state: &AdminState, jar: CookieJar) -> AppResult<CookieJar> {
    if let Some(c) = jar.get(SESSION_COOKIE) {
        sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(token_hash(c.value()))
            .execute(&state.db)
            .await?;
    }
    Ok(jar.remove(Cookie::build(SESSION_COOKIE).path("/").secure(true)))
}

fn session_cookie(token: String, ttl: i64) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(true)
        .same_site(SameSite::Lax)
        .max_age(cookie::time::Duration::seconds(ttl))
        .build()
}

/// Derive a cookie name without putting untrusted callback text into a response header.
pub(crate) fn sso_binding_cookie_name(pending_state: &str) -> String {
    format!(
        "{SSO_BINDING_COOKIE}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(pending_state.as_bytes()))
    )
}

/// Bind one pending flow to this host. The `__Host-` prefix requires Secure, no Domain and
/// Path=/; a separate name for each state keeps another tab or a forged callback from clearing
/// the legitimate flow's proof. SameSite=Lax permits the IdP's top-level callback navigation.
pub(crate) fn sso_binding_cookie(
    pending_state: &str,
    value: String,
    ttl_seconds: i64,
) -> Cookie<'static> {
    Cookie::build((sso_binding_cookie_name(pending_state), value))
        .path("/")
        .http_only(true)
        .secure(true)
        .same_site(SameSite::Lax)
        .max_age(cookie::time::Duration::seconds(ttl_seconds))
        .build()
}

/// Remove only this flow's cookie, using the same host-prefix flags as when it was set.
pub(crate) fn clear_sso_binding_cookie(jar: CookieJar, pending_state: &str) -> CookieJar {
    jar.remove(
        Cookie::build(sso_binding_cookie_name(pending_state))
            .path("/")
            .http_only(true)
            .secure(true)
            .same_site(SameSite::Lax),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_five_roles_have_exact_capabilities() {
        use Capability::{
            ManageBranding, ManageDirectory, ManageMail, ManageQueue, ManageRules, ManageSpam,
            ManageUsers, ReadMail, ViewAudit, ViewDirectory, ViewMetrics, ViewQueue, ViewRules,
            ViewSpam,
        };
        let capabilities = [
            ViewDirectory,
            ManageDirectory,
            ReadMail,
            ViewAudit,
            ViewMetrics,
            ViewSpam,
            ManageSpam,
            ManageBranding,
            ViewQueue,
            ManageQueue,
            ViewRules,
            ManageRules,
            ManageUsers,
            ManageMail,
        ];
        let expected = [
            (
                Role::Observer,
                [
                    true, false, false, false, true, true, false, false, true, false, true, false,
                    false, false,
                ],
            ),
            (
                Role::Operator,
                [
                    true, true, false, false, true, true, false, false, true, true, true, true,
                    false, true,
                ],
            ),
            (
                Role::MailSupport,
                [
                    true, false, true, false, true, false, false, false, false, false, false,
                    false, false, false,
                ],
            ),
            (
                Role::ServerAdmin,
                [
                    true, false, false, false, true, true, true, false, true, false, true, false,
                    false, false,
                ],
            ),
            (Role::Admin, [true; 14]),
        ];
        for (role, grants) in expected {
            for (cap, allowed) in capabilities.into_iter().zip(grants) {
                assert_eq!(role.allows(cap), allowed, "{role:?} {cap:?}");
            }
            assert_eq!(Role::parse(role.as_str()), Some(role));
        }
        assert!(Role::parse("mail-reader").is_none());
    }
}
