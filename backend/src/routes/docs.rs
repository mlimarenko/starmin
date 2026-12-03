//! Self-hosted documentation generated from the same API contract as the clients.

use std::sync::Arc;

use axum::Router;
use utoipa::OpenApi;
use utoipa_swagger_ui::{Config, SwaggerUi};

use crate::app::AdminState;

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new().merge(
        SwaggerUi::new("/docs")
            .url("/openapi.json", super::openapi())
            .config(
                Config::new(["/api/v1/openapi.json"])
                    .persist_authorization(false)
                    .query_config_enabled(false)
                    .validator_url("none"),
            ),
    )
}

#[derive(OpenApi)]
#[openapi()]
pub(crate) struct Api;
