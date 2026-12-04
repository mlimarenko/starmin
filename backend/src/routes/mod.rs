//! HTTP API sections. Each section module exposes `router()` (mounted under `/api/v1`)
//! and `Api` (its OpenAPI paths and schemas), so sections are developed independently.

pub(crate) mod accounts;
pub(crate) mod audit;
pub(crate) mod auth;
pub(crate) mod branding;
pub(crate) mod calendar;
pub(crate) mod contacts;
pub(crate) mod docs;
pub(crate) mod domains;
pub(crate) mod lists;
pub(crate) mod mail;
pub(crate) mod mcp;
pub(crate) mod metrics;
pub(crate) mod native_directory;
pub(crate) mod preferences;
pub(crate) mod queue;
pub(crate) mod rules;
pub(crate) mod server;
pub(crate) mod spam;
pub(crate) mod tasks;
pub(crate) mod tokens;
pub(crate) mod user_auth;
pub(crate) mod user_mail;
pub(crate) mod user_rules;
pub(crate) mod users;

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::any;
use axum::routing::{get, post};
use serde::Serialize;
use utoipa::openapi::RefOr;
use utoipa::openapi::path::{Operation, PathItem};
use utoipa::openapi::response::Response;
use utoipa::{OpenApi, ToSchema};

use crate::app::{AdminState, UserState};
use crate::error::AppError;

/// The API namespace owns unknown paths; they must not inherit the UI fallback.
pub(crate) fn api(state: Arc<AdminState>) -> Router<Arc<AdminState>> {
    Router::new()
        // The nested fallback owns `/api`; its wildcard does not match `/api/`.
        .route("/api/", any(not_found))
        .nest(
            "/api",
            Router::new().nest("/v1", v1(state)).fallback(not_found),
        )
}

/// Even public browser API handlers must not accept delegated authorization headers.
async fn browser_credentials(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if request
        .headers()
        .contains_key(axum::http::header::AUTHORIZATION)
    {
        return axum::response::IntoResponse::into_response(AppError::Unauthorized);
    }
    next.run(request).await
}

async fn not_found() -> AppError {
    AppError::NotFound("API route")
}

/// The personal listener has its own API tree and never merges admin sections.
pub(crate) fn user_api() -> Router<Arc<UserState>> {
    let v1 = Router::new()
        .route("/health", get(user_health))
        .merge(user_auth::router())
        .merge(user_mail::router())
        .merge(contacts::router())
        .merge(calendar::router())
        .merge(preferences::router())
        .merge(branding::user_router())
        .merge(user_rules::router());
    Router::new()
        .route("/api/", any(not_found))
        .nest("/api", Router::new().nest("/v1", v1).fallback(not_found))
}

pub(crate) fn user_openapi() -> utoipa::openapi::OpenApi {
    let mut doc = UserCore::openapi();
    for section in [
        user_auth::Api::openapi(),
        user_mail::Api::openapi(),
        contacts::Api::openapi(),
        calendar::Api::openapi(),
        preferences::Api::openapi(),
        branding::UserApi::openapi(),
        user_rules::Api::openapi(),
    ] {
        doc.merge(section);
    }
    describe_responses(&mut doc);
    doc
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Starmin Webmail",
        description = "Personal mailbox, contacts and calendar"
    ),
    paths(user_health),
    components(schemas(crate::error::ErrorBody))
)]
struct UserCore;

#[derive(Serialize, ToSchema)]
pub(crate) struct UserHealth {
    database: bool,
    authentication_configured: bool,
}

#[utoipa::path(get, path = "/api/v1/health", tag = "health", responses((status = 200, body = UserHealth)))]
async fn user_health(State(state): State<Arc<UserState>>) -> Json<UserHealth> {
    Json(UserHealth {
        database: sqlx::query("SELECT 1").execute(&state.db).await.is_ok(),
        authentication_configured: state.auth.is_some(),
    })
}

/// Version-one routes, relative to `/api/v1`.
fn v1(state: Arc<AdminState>) -> Router<Arc<AdminState>> {
    let docs = docs::router(&state.settings.server.admin_base_path);
    let browser = Router::new()
        .route("/health", get(health))
        .route("/auth/config", get(auth::config))
        .route("/auth/me", get(auth::me))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/sso/start", get(auth::sso_start))
        .route("/auth/sso/callback", get(auth::sso_callback))
        .merge(tokens::router())
        .layer(axum::middleware::from_fn(browser_credentials));
    browser
        .merge(business_router(state))
        .merge(docs)
        .merge(mcp::router())
}

/// The same audited handlers serve browser requests and verified MCP dispatch.
pub(crate) fn business_router(state: Arc<AdminState>) -> Router<Arc<AdminState>> {
    Router::new()
        .merge(audit::router())
        .merge(accounts::router())
        .merge(domains::router())
        .merge(lists::router())
        .merge(rules::router())
        .merge(mail::router())
        .merge(queue::router())
        .merge(metrics::router())
        .merge(spam::router())
        .merge(server::router())
        .merge(tasks::router())
        .merge(branding::router())
        .merge(users::router())
        .merge(native_directory::router())
        .route_layer(axum::middleware::from_fn_with_state(
            state,
            crate::auth::api_token::credentials,
        ))
}

/// OpenAPI document of the whole API.
pub(crate) fn openapi() -> utoipa::openapi::OpenApi {
    let mut doc = Core::openapi();
    doc.merge(business_openapi());
    doc.merge(tokens::Api::openapi());
    doc.merge(mcp::Api::openapi());
    doc.merge(docs::Api::openapi());
    describe_responses(&mut doc);
    doc
}

fn operations(item: &mut PathItem) -> impl Iterator<Item = &mut Operation> {
    [
        &mut item.get,
        &mut item.put,
        &mut item.post,
        &mut item.delete,
        &mut item.patch,
        &mut item.head,
        &mut item.options,
        &mut item.trace,
    ]
    .into_iter()
    .flatten()
}

fn describe_response(code: &str, response: &mut RefOr<Response>) {
    if let RefOr::T(response) = response
        && response.description.is_empty()
    {
        axum::http::StatusCode::from_bytes(code.as_bytes())
            .ok()
            .and_then(|status| status.canonical_reason())
            .unwrap_or("Response")
            .clone_into(&mut response.description);
    }
}

/// OpenAPI 3.1 requires descriptions even for responses without a body.
fn describe_responses(doc: &mut utoipa::openapi::OpenApi) {
    for item in doc.paths.paths.values_mut() {
        for operation in operations(item) {
            for (code, response) in &mut operation.responses.responses {
                describe_response(code, response);
            }
        }
    }
    if let Some(components) = &mut doc.components {
        for (name, response) in &mut components.responses {
            describe_response(name, response);
        }
    }
}

/// Credential management and authentication are intentionally not business tools.
pub(crate) fn business_openapi() -> utoipa::openapi::OpenApi {
    let mut doc = BusinessSchemas::openapi();
    for section in [
        accounts::Api::openapi(),
        lists::Api::openapi(),
        rules::Api::openapi(),
        mail::Api::openapi(),
        queue::Api::openapi(),
        metrics::Api::openapi(),
        spam::Api::openapi(),
        server::Api::openapi(),
        domains::Api::openapi(),
        tasks::Api::openapi(),
        audit::Api::openapi(),
        branding::Api::openapi(),
        users::Api::openapi(),
        native_directory::openapi(),
    ] {
        doc.merge(section);
    }
    doc.components
        .as_mut()
        .expect("business schemas")
        .add_security_scheme(
            "apiToken",
            utoipa::openapi::security::SecurityScheme::Http(utoipa::openapi::security::Http::new(
                utoipa::openapi::security::HttpAuthScheme::Bearer,
            )),
        );
    for (path, item) in &mut doc.paths.paths {
        for operation in operations(item) {
            operation.security = Some(vec![utoipa::openapi::security::SecurityRequirement::new(
                "apiToken",
                Vec::<String>::new(),
            )]);
        }
        // Public branding reads are also used by the unauthenticated sign-in screen.
        if matches!(
            path.as_str(),
            "/api/v1/branding" | "/api/v1/branding/favicon"
        ) && let Some(operation) = &mut item.get
        {
            operation.security = Some(Vec::new());
        }
    }
    describe_responses(&mut doc);
    doc
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Starmin",
        description = "Web admin panel for the Stalwart mail server"
    ),
    paths(
        health,
        auth::config,
        auth::me,
        auth::login,
        auth::logout,
        auth::sso_start,
        auth::sso_callback
    )
)]
struct Core;

#[derive(OpenApi)]
#[openapi(components(schemas(crate::error::ErrorBody, crate::table_query::SortDirection)))]
struct BusinessSchemas;

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Health {
    pub(crate) database: bool,
    pub(crate) stalwart: bool,
}

/// Readiness: the panel database and Stalwart respond.
#[utoipa::path(get, path = "/api/v1/health", tag = "health", responses((status = 200, body = Health)))]
pub(crate) async fn health(State(state): State<Arc<AdminState>>) -> Json<Health> {
    let database = sqlx::query("SELECT 1").execute(&state.db).await.is_ok();
    let stalwart = state.directory.domains(&state.stalwart).await.is_ok();
    Json(Health { database, stalwart })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_descriptions_preserve_explicit_text_and_references() {
        let mut empty = RefOr::T(Response::new(""));
        describe_response("204", &mut empty);
        assert_eq!(
            serde_json::to_value(empty).unwrap()["description"],
            "No Content"
        );

        let mut explicit = RefOr::T(Response::new("Delivery has been scheduled"));
        describe_response("200", &mut explicit);
        assert_eq!(
            serde_json::to_value(explicit).unwrap()["description"],
            "Delivery has been scheduled"
        );

        let mut reference = RefOr::Ref(utoipa::openapi::Ref::from_response_name("Shared"));
        let before = serde_json::to_value(&reference).unwrap();
        describe_response("200", &mut reference);
        assert_eq!(serde_json::to_value(reference).unwrap(), before);

        let mut default = RefOr::T(Response::new(""));
        describe_response("default", &mut default);
        assert_eq!(
            serde_json::to_value(default).unwrap()["description"],
            "Response"
        );
    }

    #[test]
    fn published_response_objects_have_descriptions() {
        for api in [openapi(), user_openapi(), business_openapi()] {
            let document = serde_json::to_value(api).unwrap();
            let mut checked = 0;
            for (path, item) in document["paths"].as_object().unwrap() {
                for (method, operation) in item.as_object().unwrap() {
                    if let Some(responses) = operation["responses"].as_object() {
                        for (status, response) in responses {
                            if response.get("$ref").is_none() {
                                assert!(
                                    response["description"].is_string(),
                                    "missing response description: {method} {path} {status}"
                                );
                                checked += 1;
                            }
                        }
                    }
                }
            }
            if let Some(responses) = document["components"]["responses"].as_object() {
                for (name, response) in responses {
                    if response.get("$ref").is_none() {
                        assert!(response["description"].is_string(), "component {name}");
                        checked += 1;
                    }
                }
            }
            assert_ne!(checked, 0);
        }
    }

    #[test]
    fn table_operations_have_resolved_sort_direction_and_unique_facet_ids() {
        let document = serde_json::to_value(openapi()).unwrap();
        assert_eq!(
            document["components"]["schemas"]["SortDirection"]["enum"],
            serde_json::json!(["asc", "desc"])
        );
        for (section, operation) in [
            ("accounts", "account_facets"),
            ("lists", "list_facets"),
            ("queue", "queue_facets"),
            ("audit", "audit_facets"),
        ] {
            let path = format!("/api/v1/{section}/facets");
            assert_eq!(document["paths"][path]["get"]["operationId"], operation);
        }
    }
}
