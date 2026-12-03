//! Administrator-only native settings. Registry storage and runtime activation are distinct.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post},
};
use serde_json::json;
use utoipa::OpenApi;

use crate::{
    app::AdminState,
    audit,
    auth::{Capability, Operator},
    error::{AppError, AppResult},
    server::{
        Activation, ListenerProtocol, ListenerView, SaveResult, SettingsPatch, SettingsSection,
        SettingsView,
        blocked_ips::{self, BlockedIpView, BlockedIps, UnblockRequest, UnblockResult},
        operations::{
            AuthResult, DiagnosticFixture, DiagnosticsRequest, DiagnosticsResult, DmarcPolicy,
            LogDetail, LogEntry, LogEvent, LogLevel, LogsRequest, LogsResult, ServerAction,
            ServerActionRequest, ServerActionResult, SpamVerdict,
        },
    },
    stalwart::SINGLETON_ID,
};

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route(
            "/server/settings",
            get(server_settings).patch(save_server_settings),
        )
        .route("/server/actions", post(run_server_action))
        .route("/server/diagnostics", post(run_server_diagnostic))
        .route("/server/logs", get(server_logs))
        .route("/server/blocked-ips", get(blocked_ips))
        .route("/server/blocked-ips/{id}/unblock", post(unblock_ip))
}

#[derive(OpenApi)]
#[openapi(
    paths(
        server_settings,
        save_server_settings,
        run_server_action,
        run_server_diagnostic,
        server_logs,
        blocked_ips,
        unblock_ip
    ),
    components(schemas(
        SettingsPatch,
        SettingsSection,
        SettingsView,
        SaveResult,
        Activation,
        ServerAction,
        ServerActionRequest,
        ServerActionResult,
        DiagnosticFixture,
        DiagnosticsRequest,
        DiagnosticsResult,
        SpamVerdict,
        AuthResult,
        DmarcPolicy,
        LogsRequest,
        LogsResult,
        LogEntry,
        LogDetail,
        LogEvent,
        BlockedIpView,
        BlockedIps,
        UnblockRequest,
        UnblockResult,
        LogLevel,
        crate::server::JmapSettings,
        crate::server::ImapSettings,
        crate::server::HttpSettings,
        crate::server::RetentionSettings,
        crate::server::Rate,
        crate::server::smtp::SmtpSessionSettings,
        crate::server::smtp::SmtpDataSettings,
        crate::server::smtp::SmtpRcptSettings,
        crate::server::smtp::SmtpSessionChanges,
        crate::server::smtp::SmtpDataChanges,
        crate::server::smtp::SmtpRcptChanges,
        crate::server::smtp::NumericChange,
        crate::server::smtp::NumericFallback,
        crate::server::smtp::SystemSettings,
        crate::server::smtp::SystemChanges,
        ListenerView,
        ListenerProtocol
    ))
)]
pub(crate) struct Api;

/// List the native blocked IP registry. Incomplete native responses fail closed.
#[utoipa::path(get, path = "/api/v1/server/blocked-ips", tag = "server",
    responses((status = 200, body = BlockedIps), (status = 403), (status = 502)))]
async fn blocked_ips(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<BlockedIps>> {
    op.require(Capability::ViewServer)?;
    audit::run(
        &state.db,
        &op,
        "server.blocked_ips.read",
        "global",
        json!({}),
        async { Ok(Json(blocked_ips::list(&state.stalwart).await?)) },
    )
    .await
}

/// Removal is not atomic with the stale-record check. An audit failure can follow a completed removal; inspect before retrying.
#[utoipa::path(post, path = "/api/v1/server/blocked-ips/{id}/unblock", tag = "server",
    params(("id" = String, Path, description = "Native blocked IP ID")), request_body = UnblockRequest,
    responses((status = 200, body = UnblockResult), (status = 400), (status = 403),
        (status = 409, body = crate::error::ErrorBody), (status = 500, description = "Audit failure may follow removal; inspect before retrying"), (status = 502)))]
async fn unblock_ip(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    body: Result<Json<UnblockRequest>, axum::extract::rejection::JsonRejection>,
) -> AppResult<Json<UnblockResult>> {
    op.require(Capability::ManageServer)?;
    op.require(Capability::RunServerActions)?;
    let Json(request) = body.map_err(|_| {
        AppError::invalid(
            "server.blocked_ip_invalid_confirmation",
            "Invalid unblock confirmation",
        )
    })?;
    blocked_ips::validate(&id, &request)?;
    audit::run(
        &state.db,
        &op,
        "server.blocked_ips.unblock",
        &id,
        json!({"expected":request.expected}),
        async {
            Ok(Json(
                blocked_ips::unblock(&state.stalwart, &id, &request).await?,
            ))
        },
    )
    .await
}

async fn read_native(state: &AdminState, section: &SettingsPatch) -> AppResult<serde_json::Value> {
    state
        .stalwart
        .manage_singleton(section.object(), section.properties())
        .await?
        .ok_or_else(|| AppError::upstream("native settings singleton unavailable"))
}

async fn read_section(state: &AdminState, section: &SettingsPatch) -> AppResult<SettingsSection> {
    let value = read_native(state, section).await?;
    section.readback(&value)
}

/// Read native registry values, which may include native defaults. Activation is not observable.
#[utoipa::path(get, path = "/api/v1/server/settings", tag = "server",
    responses((status = 200, body = SettingsView), (status = 403), (status = 502)))]
async fn server_settings(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<SettingsView>> {
    op.require(Capability::ViewServer)?;
    audit::run(
        &state.db,
        &op,
        "server.settings.read",
        "global",
        json!({}),
        async {
            let mut settings = Vec::new();
            for section in SettingsPatch::sections() {
                settings.push(read_section(&state, &section).await?);
            }
            let native_listeners = crate::directory::load_all(
                &state.stalwart,
                "NetworkListener",
                ListenerView::PROPERTIES,
            )
            .await?;
            let listeners = native_listeners
                .iter()
                .map(ListenerView::from_native)
                .collect::<AppResult<Vec<_>>>()?;
            Ok(Json(SettingsView {
                settings,
                activation: Activation::Unknown,
                listeners,
            }))
        },
    )
    .await
}

/// Save one singleton's dirty properties. No implicit reload; success requires acknowledgement and readback.
/// Failure after a write can mean the values were saved; reload and re-read before retrying.
#[utoipa::path(patch, path = "/api/v1/server/settings", tag = "server", request_body = SettingsPatch,
    responses(
        (status = 200, body = SaveResult), (status = 400), (status = 403),
        (status = 409, description = "Native rejection or unconfirmed save/readback. A write may already be stored; activation is unknown. Re-read before retrying.", body = crate::error::ErrorBody),
        (status = 500, description = "Internal or audit failure. A native write may already be stored; activation is unknown. Re-read before retrying.", body = crate::error::ErrorBody),
        (status = 502)
    ))]
async fn save_server_settings(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: Result<Json<SettingsPatch>, axum::extract::rejection::JsonRejection>,
) -> AppResult<Json<SaveResult>> {
    op.require(Capability::ManageServer)?;
    let Json(section) = body.map_err(|_| {
        AppError::invalid("server.invalid_settings", "Invalid server settings patch")
    })?;
    if !matches!(
        section,
        SettingsPatch::SmtpSession(_)
            | SettingsPatch::SmtpData(_)
            | SettingsPatch::SmtpRcpt(_)
            | SettingsPatch::System(_)
    ) {
        section.patch()?;
    }
    audit::run(
        &state.db,
        &op,
        "server.settings.update",
        section.object(),
        json!({}),
        async {
            let patch = if matches!(
                section,
                SettingsPatch::SmtpSession(_)
                    | SettingsPatch::SmtpData(_)
                    | SettingsPatch::SmtpRcpt(_)
                    | SettingsPatch::System(_)
            ) {
                section.native_patch(&read_native(&state, &section).await?)?
            } else {
                section.patch()?
            };
            let requested = patch.clone();
            state
                .stalwart
                .manage_set(section.object(), json!({"update":{SINGLETON_ID:patch}}))
                .await
                .map_err(|error| match error {
                    AppError::Upstream(_) => save_unknown(),
                    error => error,
                })?;
            let actual = read_native(&state, &section)
                .await
                .map_err(|_| save_unknown())?;
            let settings = section.readback(&actual).map_err(|_| save_unknown())?;
            if requested.as_object().is_none_or(|fields| {
                fields
                    .iter()
                    .any(|(key, value)| actual.pointer(&format!("/{key}")) != Some(value))
            }) {
                return Err(save_unknown());
            }
            Ok(Json(SaveResult {
                saved: true,
                settings,
                activation: if matches!(section, SettingsPatch::System(_)) {
                    Activation::PendingRestart
                } else {
                    Activation::PendingReload
                },
            }))
        },
    )
    .await
}

fn save_unknown() -> AppError {
    AppError::conflict(
        "server.save_unknown",
        "The write may have been saved; read settings before retrying. Activation is unknown",
    )
}

/// Explicit predefined action; acknowledgement does not guarantee runtime activation.
#[utoipa::path(post, path = "/api/v1/server/actions", tag = "server", operation_id = "run_server_action", request_body = ServerActionRequest,
    responses((status = 200, body = ServerActionResult), (status = 400), (status = 403), (status = 409), (status = 502)))]
async fn run_server_action(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: Result<Json<ServerActionRequest>, axum::extract::rejection::JsonRejection>,
) -> AppResult<Json<ServerActionResult>> {
    op.require(Capability::RunServerActions)?;
    let Json(request) = body.map_err(|_| {
        AppError::invalid("server.invalid_settings", "Invalid server action request")
    })?;
    let arguments = request.native_arguments()?;
    audit::run(
        &state.db,
        &op,
        "server.actions.run",
        "global",
        json!({"action":request.action}),
        async {
            let native = state
                .stalwart
                .manage_bounded("x:Action/set", arguments)
                .await?;
            let result = request.project_native(&native)?;
            if matches!(
                request.action,
                ServerAction::ReloadSettings | ServerAction::InvalidateCaches
            ) {
                state.directory.invalidate().await;
            }
            Ok(Json(result))
        },
    )
    .await
}

/// Runs a fixed synthetic fixture; no caller-supplied content or network target is accepted.
#[utoipa::path(post, path = "/api/v1/server/diagnostics", tag = "server", operation_id = "run_server_diagnostic", request_body = DiagnosticsRequest,
    responses((status = 200, body = DiagnosticsResult), (status = 400), (status = 403), (status = 409), (status = 502)))]
async fn run_server_diagnostic(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: Result<Json<DiagnosticsRequest>, axum::extract::rejection::JsonRejection>,
) -> AppResult<Json<DiagnosticsResult>> {
    op.require(Capability::RunDiagnostics)?;
    let Json(request) = body
        .map_err(|_| AppError::invalid("server.invalid_settings", "Invalid diagnostic request"))?;
    if !request.confirm {
        return Err(AppError::invalid(
            "server.confirm_required",
            "Explicit confirmation is required",
        ));
    }
    audit::run(
        &state.db,
        &op,
        "server.diagnostics.run",
        "global",
        json!({"fixture":request.fixture}),
        async {
            let native = state
                .stalwart
                .manage_bounded("x:Action/set", request.native_arguments())
                .await?;
            Ok(Json(request.project_native(&native)?))
        },
    )
    .await
}

/// Read one bounded page of native logs and decoded operational details.
#[utoipa::path(get, path = "/api/v1/server/logs", tag = "server", operation_id = "server_logs", params(LogsRequest),
    responses((status = 200, body = LogsResult), (status = 400), (status = 403), (status = 502, description = "Native logs unavailable or malformed")))]
async fn server_logs(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    query: Result<Query<LogsRequest>, axum::extract::rejection::QueryRejection>,
) -> AppResult<Json<LogsResult>> {
    op.require(Capability::ViewServer)?;
    let Query(request) =
        query.map_err(|_| AppError::invalid("server.invalid_logs", "Invalid log page request"))?;
    let arguments = request.native_arguments()?;
    audit::run(
        &state.db,
        &op,
        "server.logs.read",
        "global",
        json!({"limit":request.limit,"event":request.event}),
        async {
            // Validated input cannot fix a missing tracer or another native configuration failure.
            let query = state
                .stalwart
                .manage_bounded("x:Log/query", arguments)
                .await
                .map_err(AppError::upstream)?;
            let ids = request.native_ids(&query)?;
            if ids.is_empty() {
                return Ok(Json(LogsResult {
                    available: true,
                    pagination_limited: false,
                    entries: Vec::new(),
                    next_cursor: None,
                }));
            }
            let native = state
                .stalwart
                .manage_bounded("x:Log/get", request.native_get_arguments(&ids)?)
                .await
                .map_err(AppError::upstream)?;
            Ok(Json(request.project_native(&ids, &native)?))
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_contract_distinguishes_confirmed_storage_from_error_outcomes() {
        let document = serde_json::to_value(Api::openapi()).unwrap();
        let responses = &document["paths"]["/api/v1/server/settings"]["patch"]["responses"];
        assert_eq!(
            responses["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/SaveResult"
        );
        for status in ["409", "500"] {
            assert_eq!(
                responses[status]["content"]["application/json"]["schema"]["$ref"],
                "#/components/schemas/ErrorBody"
            );
            let description = responses[status]["description"].as_str().unwrap();
            assert!(description.contains("may already be stored"));
            assert!(description.contains("activation is unknown"));
        }
        assert_eq!(
            document["components"]["schemas"]["Activation"]["enum"],
            json!(["unknown", "pending_reload", "pending_restart"])
        );
    }

    #[test]
    fn log_event_selectors_are_closed_and_exposed_to_clients() {
        let document = serde_json::to_value(Api::openapi()).unwrap();
        assert_eq!(
            document["components"]["schemas"]["LogEvent"]["enum"],
            json!([
                "auth",
                "security",
                "delivery",
                "smtp",
                "imap",
                "http",
                "pop3",
                "managesieve",
                "jmap",
                "message-ingest",
                "spam",
                "queue",
                "message-ingest-spam",
                "message-ingest-ham",
                "smtp-dkim-fail",
                "smtp-dkim2-fail",
                "smtp-dmarc-fail",
                "smtp-spf-ehlo-fail",
                "smtp-spf-from-fail",
                "smtp-iprev-fail",
                "spam-classify",
                "spam-dnsbl-error",
                "spam-pyzor-error"
            ])
        );
    }
}
