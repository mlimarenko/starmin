//! Self-hosted documentation generated from the same API contract as the clients.

use std::sync::Arc;

use axum::{Json, Router, response::Redirect, routing::get};
use utoipa::OpenApi;
use utoipa::openapi::Server;
use utoipa_swagger_ui::{Config, SwaggerUi};

use crate::app::AdminState;
use crate::config::AdminBasePath;

pub(crate) fn router(base: &AdminBasePath) -> Router<Arc<AdminState>> {
    let redirect = base.path("/api/v1/docs/");
    let ui: Router<_> = SwaggerUi::new("/")
        .config(
            Config::new([base.path("/api/v1/openapi.json")])
                .persist_authorization(false)
                .query_config_enabled(false)
                .validator_url("none"),
        )
        .into();
    let mut document = super::openapi();
    if !base.prefix().is_empty() {
        document.servers = Some(vec![Server::new(base.prefix())]);
    }
    Router::new()
        .route("/openapi.json", get(move || async { Json(document) }))
        .route("/docs", get(move || async move { Redirect::to(&redirect) }))
        .nest("/docs/", ui)
}

#[derive(OpenApi)]
#[openapi()]
pub(crate) struct Api;
