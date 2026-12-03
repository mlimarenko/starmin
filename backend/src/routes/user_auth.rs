//! Authentication routes on the isolated mail-user listener.

use crate::{
    app::UserState,
    auth::user::{self, LocalSession, UserMe},
    error::{AppError, AppResult},
};
use axum::{
    Json, Router,
    extract::{ConnectInfo, Query, State},
    http::{HeaderMap, StatusCode},
    response::Redirect,
    routing::{get, post},
};
use axum_extra::extract::cookie::CookieJar;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utoipa::{IntoParams, ToSchema};

#[derive(Serialize, ToSchema)]
pub(crate) struct UserAuthConfig {
    /// Configuration only, not a claim that an external issuer's bearer is accepted.
    pub(crate) configured: bool,
}

#[utoipa::path(get, path="/api/v1/auth/config", tag="auth", responses((status=200, body=UserAuthConfig)))]
async fn config(State(state): State<Arc<UserState>>) -> Json<UserAuthConfig> {
    Json(UserAuthConfig {
        configured: state.auth.is_some(),
    })
}

#[utoipa::path(get, path="/api/v1/auth/me", tag="auth", responses((status=200, body=UserMe), (status=401)))]
async fn me(session: LocalSession) -> AppResult<Json<UserMe>> {
    // Local login snapshot and CSRF only; native data routes still require a fresh User grant.
    Ok(Json(session.profile().await?))
}

#[utoipa::path(get, path="/api/v1/auth/sso/start", tag="auth", responses((status=303), (status=401)))]
async fn start(
    State(state): State<Arc<UserState>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
) -> AppResult<(CookieJar, Redirect)> {
    let auth = state.auth.as_ref().ok_or(AppError::Unauthorized)?;
    let ip = user::client_ip(peer, &headers, &state);
    let started = auth.start(&state.db, Some(&ip)).await?;
    let jar = jar.add(user::cookie(
        user::binding_cookie_name(&started.state),
        started.binding,
        600,
    ));
    Ok((jar, Redirect::to(started.url.as_str())))
}

#[derive(Deserialize, IntoParams)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
    iss: Option<String>,
    error: Option<String>,
}

#[utoipa::path(get, path="/api/v1/auth/sso/callback", tag="auth", params(Callback), responses((status=303)))]
async fn callback(
    State(state): State<Arc<UserState>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Query(query): Query<Callback>,
) -> (CookieJar, Redirect) {
    let outcome = async {
        let auth = state.auth.as_ref().ok_or(AppError::Unauthorized)?;
        if query.error.is_some() {
            return Err(AppError::Unauthorized);
        }
        let pending = query.state.as_deref().ok_or(AppError::Unauthorized)?;
        let name = user::binding_cookie_name(pending);
        let binding = jar.get(&name).ok_or(AppError::Unauthorized)?.value();
        let proof = user::CallbackProof {
            state: pending,
            binding,
            code: query.code.as_deref().ok_or(AppError::Unauthorized)?,
            issuer: query.iss.as_deref().ok_or(AppError::Unauthorized)?,
        };
        let (token, _) = auth
            .finish(&state, proof, user::client_ip(peer, &headers, &state))
            .await?;
        Ok::<_, AppError>((token, name, auth.ttl()))
    }
    .await;
    match outcome {
        Ok((token, name, ttl)) => (
            jar.remove(user::cookie(name, String::new(), 0))
                .add(user::cookie(user::SESSION_COOKIE.into(), token, ttl)),
            Redirect::to("/"),
        ),
        // Never expose an IdP's error, token, authorization code or callback state in a URL.
        Err(_) => (jar, Redirect::to("/sign-in?error=auth.required")),
    }
}

#[utoipa::path(post, path="/api/v1/auth/logout", tag="auth", responses((status=204), (status=401), (status=403)))]
async fn logout(
    State(state): State<Arc<UserState>>,
    session: LocalSession,
    jar: CookieJar,
) -> AppResult<(CookieJar, StatusCode)> {
    Ok((
        user::logout(&state, session, jar).await?,
        StatusCode::NO_CONTENT,
    ))
}

pub(crate) fn router() -> Router<Arc<UserState>> {
    Router::new()
        .route("/auth/config", get(config))
        .route("/auth/me", get(me))
        .route("/auth/sso/start", get(start))
        .route("/auth/sso/callback", get(callback))
        .route("/auth/logout", post(logout))
}

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(config, me, start, callback, logout),
    components(schemas(UserAuthConfig, UserMe))
)]
pub(crate) struct Api;
