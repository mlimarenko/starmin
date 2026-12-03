//! Local presentation preferences of the signed-in mail user.
//!
//! The user is resolved from the host-bound session; the `(issuer, subject)` pair is taken from
//! the authenticated principal, never from the request. Only presentation choices live here —
//! identities, signatures and Sieve rules stay in Stalwart (see `crate::sieve`).

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::get;
use serde_json::json;
use utoipa::OpenApi;

use crate::app::UserState;
use crate::audit;
use crate::auth::user::User;
use crate::error::AppResult;
use crate::preferences::{self, Preferences};

pub(crate) fn router() -> Router<Arc<UserState>> {
    Router::new().route("/preferences", get(get_preferences).put(put_preferences))
}

#[derive(OpenApi)]
#[openapi(
    paths(get_preferences, put_preferences),
    components(schemas(
        Preferences,
        crate::preferences::Locale,
        crate::preferences::Theme,
        crate::preferences::Density
    ))
)]
pub(crate) struct Api;

/// The user's stored preferences, or the built-in defaults when none were saved yet.
#[utoipa::path(get, path = "/api/v1/preferences", operation_id = "user_preferences_get",
    tag = "personal preferences", responses((status = 200, body = Preferences)))]
async fn get_preferences(
    State(state): State<Arc<UserState>>,
    user: User,
) -> AppResult<Json<Preferences>> {
    let stored = preferences::load(&state.db, &user.issuer, &user.subject).await?;
    Ok(Json(stored.unwrap_or_default()))
}

/// Replace the user's presentation preferences. Absent fields keep no meaning: the body is the
/// complete set, so the stored row is always exactly what was validated.
#[utoipa::path(put, path = "/api/v1/preferences", operation_id = "user_preferences_put",
    tag = "personal preferences", request_body = Preferences,
    responses((status = 200, body = Preferences), (status = 400)))]
async fn put_preferences(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(preferences): Json<Preferences>,
) -> AppResult<Json<Preferences>> {
    preferences.validate()?;
    audit::run(
        &state.db,
        &user,
        "preferences.update",
        &user.subject,
        json!({}),
        async {
            preferences::save(&state.db, &user.issuer, &user.subject, &preferences).await?;
            Ok(Json(preferences))
        },
    )
    .await
}
