//! One scoped Bearer verifier for REST requests and MCP business dispatch.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, header, request::Parts};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};

use crate::app::AdminState;
use crate::auth::{Delegation, Operator, Role, token_hash};
use crate::error::{AppError, AppResult};

// Only trusted server code can construct this marker, never a request header or cookie.
#[derive(Clone)]
struct VerifiedOperator(Operator);

pub(crate) fn verified_operator(parts: &Parts) -> Option<Operator> {
    parts
        .extensions
        .get::<VerifiedOperator>()
        .map(|op| op.0.clone())
}

pub(crate) fn authorize(request: &mut Request, operator: Operator) {
    request.extensions_mut().insert(VerifiedOperator(operator));
}

#[derive(sqlx::FromRow)]
struct BearerRow {
    id: i64,
    owner_id: i64,
    login: String,
    display_name: String,
    role: String,
    capabilities: sqlx::types::Json<Vec<crate::auth::Capability>>,
}

pub(crate) fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> AppResult<Option<&'a str>> {
    let mut values = headers.get_all(name).iter();
    let first = values.next();
    if values.next().is_some() {
        return Err(AppError::Unauthorized);
    }
    first
        .map(|value| value.to_str().map_err(|_| AppError::Unauthorized))
        .transpose()
}

pub(crate) fn origin_allowed(headers: &HeaderMap, origin: &str) -> bool {
    let values: Vec<_> = headers.get_all(header::ORIGIN).iter().collect();
    values.is_empty()
        || (values.len() == 1 && values[0].to_str().is_ok_and(|value| value == origin))
}

pub(crate) async fn authenticate(state: &AdminState, headers: &HeaderMap) -> AppResult<Operator> {
    let value = single_header(headers, "authorization")?.ok_or(AppError::Unauthorized)?;
    let (scheme, secret) = value.split_once(' ').ok_or(AppError::Unauthorized)?;
    // A credential is opaque: its stored hash, not its display prefix, proves its identity.
    if !scheme.eq_ignore_ascii_case("Bearer")
        || !(43..=256).contains(&secret.len())
        || !secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(AppError::Unauthorized);
    }
    let row: BearerRow = sqlx::query_as("SELECT t.id, t.owner_id, u.login, u.display_name, u.role, t.capabilities FROM api_tokens t JOIN users u ON u.id = t.owner_id WHERE t.token_hash = $1 AND t.revoked_at IS NULL AND t.expires_at > clock_timestamp() AND NOT u.disabled")
        .bind(token_hash(secret)).fetch_optional(&state.db).await?.ok_or(AppError::Unauthorized)?;
    Ok(Operator {
        user_id: row.owner_id,
        login: row.login,
        name: row.display_name,
        role: Role::parse(&row.role).ok_or(AppError::Unauthorized)?,
        delegation: Some(Delegation {
            token_id: row.id,
            capabilities: row.capabilities.0,
        }),
        csrf_token: String::new(),
        ip: None,
    })
}

/// Authenticate every delegated business request, including public document handlers.
pub(crate) async fn credentials(
    State(state): State<Arc<AdminState>>,
    mut request: Request,
    next: Next,
) -> Response {
    if request.headers().contains_key(header::AUTHORIZATION) {
        if !origin_allowed(
            request.headers(),
            &state
                .settings
                .server
                .admin
                .public_origin
                .origin()
                .ascii_serialization(),
        ) {
            return AppError::Forbidden.into_response();
        }
        let mut operator = match authenticate(&state, request.headers()).await {
            Ok(operator) => operator,
            Err(error) => return error.into_response(),
        };
        let peer = request
            .extensions()
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|peer| peer.0);
        operator.ip =
            crate::auth::client_ip(peer, request.headers(), &state).map(|ip| ip.to_string());
        authorize(&mut request, operator);
    }
    next.run(request).await
}
