//! API errors. Every error carries a stable machine `code` (the web UI translates it) and an
//! English `message`; the underlying cause of upstream and internal errors is only logged.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, thiserror::Error)]
pub(crate) enum AppError {
    #[error("sign-in required")]
    Unauthorized,
    #[error("not allowed")]
    Forbidden,
    #[error("requested capabilities are not available to the owner")]
    TokenScopeDenied,
    #[error("{0} not found")]
    NotFound(&'static str),
    /// The request is invalid; `code` names the rule, e.g. `validation.local_part`.
    #[error("{message}")]
    Invalid { code: &'static str, message: String },
    /// The change conflicts with existing state, e.g. `address.taken`.
    #[error("{message}")]
    Conflict { code: &'static str, message: String },
    #[error("{message}")]
    Unsupported { code: &'static str, message: String },
    /// Only allowlisted native property roots survive the transport boundary.
    #[error("Stalwart rejected the change")]
    NativeInvalidProperties(Vec<NativeProperty>),
    #[error("too many attempts, try again later")]
    TooManyRequests,
    #[error("Stalwart is unavailable or returned an error")]
    Upstream(#[source] Cause),
    #[error("internal error")]
    Internal(#[source] Cause),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeProperty {
    NextRetry,
}

/// The only API failures eligible for issue reporting. Causes stay in the existing log path.
#[derive(Clone, Copy)]
pub(crate) enum ServerFailure {
    Upstream,
    Internal,
}

impl ServerFailure {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Upstream => "stalwart.unavailable",
            Self::Internal => "internal",
        }
    }
}

/// Original error: logged, never shown to the user.
#[derive(Debug)]
pub(crate) struct Cause(Box<dyn std::error::Error + Send + Sync>);

impl std::fmt::Display for Cause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Cause {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}

impl AppError {
    pub(crate) fn internal(e: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self::Internal(Cause(e.into()))
    }

    pub(crate) fn upstream(e: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self::Upstream(Cause(e.into()))
    }

    pub(crate) fn invalid(code: &'static str, message: impl Into<String>) -> Self {
        Self::Invalid {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::Conflict {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Unauthorized => "auth.required",
            Self::Forbidden => "auth.forbidden",
            Self::TokenScopeDenied => "tokens.scope_denied",
            Self::NotFound(_) => "not_found",
            Self::Invalid { code, .. }
            | Self::Conflict { code, .. }
            | Self::Unsupported { code, .. } => code,
            Self::NativeInvalidProperties(_) => "stalwart.rejected",
            Self::TooManyRequests => "auth.rate_limited",
            Self::Upstream(_) => ServerFailure::Upstream.code(),
            Self::Internal(_) => ServerFailure::Internal.code(),
        }
    }

    fn status(&self) -> StatusCode {
        match self {
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Forbidden | Self::TokenScopeDenied => StatusCode::FORBIDDEN,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Invalid { .. } => StatusCode::BAD_REQUEST,
            Self::Conflict { .. } | Self::NativeInvalidProperties(_) => StatusCode::CONFLICT,
            Self::Unsupported { .. } => StatusCode::NOT_IMPLEMENTED,
            Self::TooManyRequests => StatusCode::TOO_MANY_REQUESTS,
            Self::Upstream(_) => StatusCode::BAD_GATEWAY,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ErrorBody {
    /// Stable machine code, e.g. `address.taken`.
    pub(crate) code: String,
    /// English description for logs and API clients.
    pub(crate) message: String,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            code: self.code().to_owned(),
            message: self.to_string(),
        };
        let mut response = (self.status(), Json(body)).into_response();
        let (failure, cause) = match &self {
            Self::Upstream(cause) => (ServerFailure::Upstream, cause),
            Self::Internal(cause) => (ServerFailure::Internal, cause),
            _ => return response,
        };
        tracing::error!(error = %cause, "{self}");
        response.extensions_mut().insert(failure);
        response
    }
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        Self::internal(e)
    }
}

pub(crate) type AppResult<T> = Result<T, AppError>;
