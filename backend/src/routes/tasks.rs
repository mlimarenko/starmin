//! Native background tasks, search-index queues and DMARC/TLS reports.
//!
//! Every read is a bounded, typed projection of the Stalwart `x:*` management objects.
//! Task and index rows carry scheduling state only. Reports expose the reporting period,
//! policy domain, organisation and aggregate counts; the native report body, source
//! addresses, recipient addresses, source IPs and failure details never leave this module.
//! Incoming ARF reports are inventory only: their `receivedAt` and `expiresAt` metadata is
//! projected, and the feedback body is never requested.
//!
//! Native permissions come from the service account's role: `sysTaskGet`, `sysTaskQuery`,
//! `sysTaskUpdate`, `sysIndexQueueStatusGet`, `sysDmarc*ReportGet/Query`,
//! `sysTls*ReportGet/Query` and read-only `sysArfExternalReportGet/Query`.
//! Rescheduling and deleting one selected incoming DMARC/TLS report require `ManageServer`.
//! Outgoing reports also need `sysDmarcInternalReportUpdate` or `sysTlsInternalReportUpdate`;
//! deleting an incoming external report needs `sysDmarcExternalReportDestroy` or
//! `sysTlsExternalReportDestroy` upstream.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State, rejection::JsonRejection};
use axum::http::StatusCode;
use axum::routing::{get, post};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, Operator};
use crate::error::{AppError, AppResult};
use crate::server::operations::native_id;
use crate::stalwart::Stalwart;

/// One page of the task queue; tasks are scheduled work, not delivered mail.
const TASK_LIMIT: usize = 100;
/// One page per report kind, so four moderate native reads bound the report section.
const REPORT_LIMIT: usize = 25;
/// A single report batch may exceed the default JSON ceiling; the whole batch is still capped.
const REPORT_BYTES: usize = 1024 * 1024;
const TASK_PROPERTIES: &[&str] = &["@type", "due", "status", "windowEnd"];
const RESCHEDULE_AUDIT_ACTION: &str = "tasks.reschedule";
const RESCHEDULE_KIND: &str = "StoreMaintenance";

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/tasks", get(list_tasks))
        .route("/tasks/index", get(index_queues))
        .route("/tasks/reports", get(reports))
        .route(
            "/tasks/reports/outgoing/{kind}/{id}/reschedule",
            post(reschedule_report),
        )
        .route(
            "/tasks/reports/incoming/{kind}/{id}/delete",
            post(delete_incoming_report),
        )
        .route("/tasks/{id}/reschedule", post(reschedule_task))
}

#[derive(OpenApi)]
#[openapi(
    paths(
        list_tasks,
        index_queues,
        reports,
        reschedule_task,
        reschedule_report,
        delete_incoming_report
    ),
    components(schemas(
        TaskList,
        TaskView,
        TaskState,
        TaskRescheduleRequest,
        IndexQueueList,
        IndexQueueView,
        IndexQueueState,
        MailReportList,
        MailReportView,
        MailReportKind,
        MailReportDirection,
        MailReportSource,
        MailReportSourceState,
        MailReportSourceView,
        ReportRescheduleRequest,
        ReportDeleteRequest
    ))
)]
pub(crate) struct Api;

/// Overall state of one scheduled native task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TaskState {
    Pending,
    Retry,
    Failed,
    Stalled,
    /// A state this panel does not know; the row stays visible without its native label.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub(crate) struct TaskView {
    pub(crate) id: String,
    /// Native task type, e.g. `DmarcReportWindow` or `DkimManagement`.
    pub(crate) kind: String,
    pub(crate) state: TaskState,
    #[serde(default)]
    pub(crate) created_at: Option<DateTime<Utc>>,
    /// Next attempt, when the native task still has a scheduled time.
    #[serde(default)]
    pub(crate) due_at: Option<DateTime<Utc>>,
    /// Failed attempt count, or the retry attempt number.
    #[serde(default)]
    pub(crate) attempt: Option<u32>,
    /// First failure, or the latest failure after a retry.
    #[serde(default)]
    pub(crate) failed_at: Option<DateTime<Utc>>,
    /// End of the reporting window for report-window tasks.
    #[serde(default)]
    pub(crate) window_end: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct TaskList {
    /// Native task count, independent of the bounded page.
    pub(crate) total: u64,
    pub(crate) items: Vec<TaskView>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskRescheduleRequest {
    /// The exact task row the operator saw; a changed task or timestamp is rejected.
    pub(crate) expected: TaskView,
    pub(crate) due_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IndexQueueState {
    Running,
    Failed,
    Unknown,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct IndexQueueView {
    pub(crate) id: String,
    /// Native index name, e.g. `email`, `calendar`, `contacts` or `file`.
    pub(crate) index: String,
    pub(crate) partition: u64,
    pub(crate) queued_updates: u64,
    pub(crate) queued_deletions: u64,
    pub(crate) state: IndexQueueState,
    pub(crate) retry_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct IndexQueueList {
    pub(crate) items: Vec<IndexQueueView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MailReportKind {
    Dmarc,
    Tls,
    /// Incoming feedback reports; inventory metadata only.
    Arf,
}

/// Selected report source family for the bounded inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MailReportSource {
    All,
    Dmarc,
    Tls,
    /// Incoming ARF reports only; this source has no outgoing variant.
    Arf,
}

impl MailReportSource {
    fn includes(self, kind: MailReportKind) -> bool {
        match self {
            Self::All => true,
            Self::Dmarc => kind == MailReportKind::Dmarc,
            Self::Tls => kind == MailReportKind::Tls,
            Self::Arf => kind == MailReportKind::Arf,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct MailReportQuery {
    /// Report source: `all` (default), `dmarc`, `tls` or `arf`.
    pub(crate) source: Option<MailReportSource>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MailReportSourceState {
    /// The native source was read and holds at least one report.
    Ready,
    /// The native source was read and holds no reports.
    Empty,
    /// The native source could not be read; this is a failure, not an empty source.
    Unavailable,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct MailReportSourceView {
    pub(crate) kind: MailReportKind,
    pub(crate) direction: MailReportDirection,
    /// Native count when the source was readable; `null` when it was unavailable.
    pub(crate) total: Option<u64>,
    /// Rows included in this bounded response for the source.
    pub(crate) returned: u64,
    /// True when the response contains fewer rows than the native query counted.
    pub(crate) bounded: bool,
    pub(crate) state: MailReportSourceState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MailReportDirection {
    /// Sent by another organisation and received by this server.
    Received,
    /// Built by this server and waiting to be sent.
    Outgoing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub(crate) struct MailReportView {
    pub(crate) id: String,
    pub(crate) kind: MailReportKind,
    pub(crate) direction: MailReportDirection,
    /// Policy domain for a DMARC report, or the local domain of an outgoing TLS report.
    pub(crate) domain: Option<String>,
    /// TLS policy domains named in the report; empty for DMARC.
    pub(crate) domains: Vec<String>,
    /// Reporting organisation, when the report body was readable.
    pub(crate) organization: Option<String>,
    pub(crate) report_id: Option<String>,
    pub(crate) period_start: Option<DateTime<Utc>>,
    pub(crate) period_end: Option<DateTime<Utc>>,
    /// Native receive time for incoming reports, or creation time for outgoing ones.
    pub(crate) stored_at: Option<DateTime<Utc>>,
    /// Native expiry time for incoming reports, or delivery time for outgoing ones.
    pub(crate) due_at: Option<DateTime<Utc>>,
    /// DMARC record count.
    pub(crate) record_count: Option<u64>,
    /// TLS policy count.
    pub(crate) policy_count: Option<u64>,
    pub(crate) successful_sessions: Option<u64>,
    pub(crate) failed_sessions: Option<u64>,
    /// False for metadata-only ARF or when no DMARC/TLS summary could be read.
    pub(crate) summary_available: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct MailReportList {
    /// Native report count, or `null` if any selected source could not be read.
    pub(crate) total: Option<u64>,
    pub(crate) items: Vec<MailReportView>,
    /// Per-source state: genuine empty, readable, bounded coverage or unavailable.
    pub(crate) sources: Vec<MailReportSourceView>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReportRescheduleRequest {
    /// The scheduled delivery time observed for this outgoing report.
    pub(crate) expected_due_at: DateTime<Utc>,
    pub(crate) due_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReportDeleteRequest {
    /// The native receive time observed for this incoming report.
    pub(crate) expected_stored_at: DateTime<Utc>,
}

#[utoipa::path(get, path = "/api/v1/tasks", tag = "tasks", operation_id = "tasks_list",
    responses((status = 200, body = TaskList), (status = 403), (status = 502)))]
pub(crate) async fn list_tasks(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<TaskList>> {
    op.require(Capability::ViewServer)?;
    audit::run(&state.db, &op, "tasks.read", "global", json!({}), async {
        Ok(Json(load_tasks(&state.stalwart).await?))
    })
    .await
}

#[utoipa::path(get, path = "/api/v1/tasks/index", tag = "tasks", operation_id = "tasks_index",
    responses((status = 200, body = IndexQueueList), (status = 403), (status = 502)))]
pub(crate) async fn index_queues(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<IndexQueueList>> {
    op.require(Capability::ViewServer)?;
    audit::run(
        &state.db,
        &op,
        "tasks.index.read",
        "global",
        json!({}),
        async { Ok(Json(load_index_queues(&state.stalwart).await?)) },
    )
    .await
}

#[utoipa::path(get, path = "/api/v1/tasks/reports", tag = "tasks", operation_id = "tasks_reports",
    params(MailReportQuery),
    responses((status = 200, body = MailReportList), (status = 403), (status = 502)))]
pub(crate) async fn reports(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(query): Query<MailReportQuery>,
) -> AppResult<Json<MailReportList>> {
    op.require(Capability::ViewServer)?;
    let source = query.source.unwrap_or(MailReportSource::All);
    audit::run(
        &state.db,
        &op,
        "tasks.reports.read",
        "global",
        json!({"source": source}),
        async { Ok(Json(load_reports(&state.stalwart, source).await?)) },
    )
    .await
}

fn require_manage_server(op: &Operator) -> AppResult<()> {
    op.require(Capability::ManageServer)
}

fn action_body<T>(body: Result<Json<T>, JsonRejection>) -> AppResult<T> {
    body.map(|Json(value)| value).map_err(|_| {
        AppError::invalid(
            "tasks.invalid_request",
            "The scheduling request is missing or malformed",
        )
    })
}

fn whole_seconds(at: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp(at.timestamp(), 0).expect("a valid timestamp")
}

fn future_due_at(at: DateTime<Utc>, now: DateTime<Utc>) -> AppResult<DateTime<Utc>> {
    let at = whole_seconds(at);
    if at <= whole_seconds(now) {
        return Err(AppError::invalid(
            "tasks.due_at",
            "The new time must be in the future",
        ));
    }
    Ok(at)
}

fn schedule_patch(id: &str, property: &str, at: DateTime<Utc>) -> Value {
    json!({"update": {(id): {(property): at.to_rfc3339_opts(SecondsFormat::Secs, true)}}})
}

fn stale_schedule() -> AppError {
    AppError::conflict(
        "tasks.stale",
        "The selected item changed or no longer exists; refresh before acting",
    )
}

fn reschedule_unconfirmed() -> AppError {
    AppError::conflict(
        "tasks.reschedule_unconfirmed",
        "Stalwart accepted the reschedule but the fresh readback did not match; refresh before retrying",
    )
}

fn reschedule_unknown() -> AppError {
    AppError::conflict(
        "tasks.reschedule_unknown",
        "The reschedule outcome is unknown; refresh before acting again",
    )
}

fn delete_unconfirmed() -> AppError {
    AppError::conflict(
        "tasks.reports.delete_unconfirmed",
        "Stalwart accepted the deletion but the report is still present; refresh before retrying",
    )
}

fn delete_unknown() -> AppError {
    AppError::conflict(
        "tasks.reports.delete_unknown",
        "The deletion outcome is unknown; refresh before acting again",
    )
}

fn delete_not_attributed() -> AppError {
    AppError::conflict(
        "tasks.reports.delete_not_attributed",
        "The report is absent, but Stalwart did not confirm that this request deleted it",
    )
}

fn delete_not_allowed() -> AppError {
    AppError::conflict(
        "tasks.reports.delete_not_allowed",
        "Only incoming DMARC and TLS reports can be deleted",
    )
}

#[utoipa::path(post, path = "/api/v1/tasks/{id}/reschedule", tag = "tasks", operation_id = "tasks_reschedule",
    params(("id" = String, Path, description = "Native task ID")), request_body = TaskRescheduleRequest,
    responses((status = 200, body = TaskView), (status = 400), (status = 403),
        (status = 409, body = crate::error::ErrorBody), (status = 502)))]
pub(crate) async fn reschedule_task(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    body: Result<Json<TaskRescheduleRequest>, JsonRejection>,
) -> AppResult<Json<TaskView>> {
    require_manage_server(&op)?;
    let request = action_body(body)?;
    if !native_id(&id) || request.expected.id != id || !token(&request.expected.kind) {
        return Err(AppError::invalid(
            "tasks.invalid_request",
            "The task ID does not match the selected task",
        ));
    }
    let details = json!({
        "kind": request.expected.kind,
        "state": request.expected.state,
        "due_at": request.due_at,
    });
    audit::run(
        &state.db,
        &op,
        RESCHEDULE_AUDIT_ACTION,
        &id,
        details,
        async {
            Ok(Json(
                reschedule_exact(&state.stalwart, &id, &request, Utc::now()).await?,
            ))
        },
    )
    .await
}

async fn reschedule_exact(
    stalwart: &Stalwart,
    id: &str,
    request: &TaskRescheduleRequest,
    now: DateTime<Utc>,
) -> AppResult<TaskView> {
    if request.expected.kind != RESCHEDULE_KIND {
        return Err(AppError::conflict(
            "tasks.reschedule_not_allowed",
            "Only a scheduled StoreMaintenance task can be rescheduled",
        ));
    }
    if !matches!(
        request.expected.state,
        TaskState::Pending | TaskState::Retry | TaskState::Stalled
    ) {
        return Err(AppError::conflict(
            "tasks.reschedule_not_allowed",
            "Only a pending, retrying or stalled task can be rescheduled",
        ));
    }
    let due_at = future_due_at(request.due_at, now)?;
    let current = fetch_task(stalwart, id).await?.ok_or_else(stale_schedule)?;
    if current != request.expected {
        return Err(stale_schedule());
    }
    let mut intended = current.clone();
    intended.due_at = Some(due_at);
    // Replacing the complete status would change its native createdAt.
    let write = stalwart
        .manage_set("Task", schedule_patch(id, "status/due", due_at))
        .await;
    confirm_reschedule(write, &current, &intended, fetch_task(stalwart, id)).await
}

async fn confirm_reschedule<T: PartialEq>(
    write: AppResult<Value>,
    before: &T,
    intended: &T,
    readback: impl Future<Output = AppResult<Option<T>>>,
) -> AppResult<T> {
    let after = readback
        .await
        .map_err(|_| reschedule_unknown())?
        .ok_or_else(reschedule_unknown)?;
    match write {
        Ok(_) if &after == intended => Ok(after),
        Ok(_) => Err(reschedule_unconfirmed()),
        Err(error) if &after == before => Err(error),
        Err(_) if &after == intended => Ok(after),
        Err(_) => Err(reschedule_unknown()),
    }
}

async fn fetch_task(stalwart: &Stalwart, id: &str) -> AppResult<Option<TaskView>> {
    fetch_one(stalwart, "Task", id, TASK_PROPERTIES)
        .await?
        .as_ref()
        .map(TaskView::from_native)
        .transpose()
}

async fn fetch_one(
    stalwart: &Stalwart,
    object: &str,
    id: &str,
    properties: &[&str],
) -> AppResult<Option<Value>> {
    let response = stalwart
        .manage_bounded(
            &format!("x:{object}/get"),
            json!({ "ids": [id], "properties": properties }),
        )
        .await?;
    let list = response
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    let not_found = match response.get("notFound") {
        Some(value) => value.as_array().ok_or_else(malformed)?.as_slice(),
        None => &[],
    };
    match (list.as_slice(), not_found) {
        ([], [missing]) if missing.as_str() == Some(id) => Ok(None),
        ([value], []) if value["id"].as_str() == Some(id) => Ok(Some(value.clone())),
        _ => Err(malformed()),
    }
}

fn malformed() -> AppError {
    AppError::upstream("Malformed native task or report response")
}

async fn query_ids(
    stalwart: &Stalwart,
    object: &str,
    limit: usize,
    sort: Value,
) -> AppResult<(Vec<String>, u64)> {
    let response = stalwart
        .manage_bounded(
            &format!("x:{object}/query"),
            json!({
                "filter": {},
                "calculateTotal": true,
                "limit": limit,
                "position": 0,
                "sort": sort,
            }),
        )
        .await?;
    if response.get("position").and_then(Value::as_u64) != Some(0) {
        return Err(malformed());
    }
    let total = response
        .get("total")
        .and_then(Value::as_u64)
        .ok_or_else(malformed)?;
    let page = response
        .get("ids")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    if page.len() > limit || page.len() as u64 > total {
        return Err(malformed());
    }
    let mut seen = HashSet::new();
    let ids = page
        .iter()
        .map(|id| {
            let id = id
                .as_str()
                .filter(|id| native_id(id))
                .ok_or_else(malformed)?;
            if !seen.insert(id.to_owned()) {
                return Err(malformed());
            }
            Ok(id.to_owned())
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok((ids, total))
}

async fn load_tasks(stalwart: &Stalwart) -> AppResult<TaskList> {
    let (ids, total) = query_ids(
        stalwart,
        "Task",
        TASK_LIMIT,
        json!([{ "property": "due", "isAscending": true }]),
    )
    .await?;
    if ids.is_empty() {
        return Ok(TaskList {
            total,
            items: Vec::new(),
        });
    }
    let response = stalwart
        .manage_bounded(
            "x:Task/get",
            json!({ "ids": ids, "properties": TASK_PROPERTIES }),
        )
        .await?;
    let list = response
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    if list.len() > ids.len() {
        return Err(malformed());
    }
    let mut by_id = HashMap::new();
    for item in list {
        let task = TaskView::from_native(item)?;
        if !ids.iter().any(|id| id == &task.id) || by_id.insert(task.id.clone(), task).is_some() {
            return Err(malformed());
        }
    }
    Ok(TaskList {
        total,
        items: ids.into_iter().filter_map(|id| by_id.remove(&id)).collect(),
    })
}

impl TaskView {
    fn from_native(value: &Value) -> AppResult<Self> {
        let id = native_text(value, "id", 13)
            .filter(|id| native_id(id))
            .ok_or_else(malformed)?;
        let kind = native_text(value, "@type", 64)
            .filter(|kind| token(kind))
            .ok_or_else(malformed)?;
        let status = value
            .get("status")
            .filter(|status| status.is_object())
            .ok_or_else(malformed)?;
        let state = match status.get("@type").and_then(Value::as_str) {
            Some("Pending") => TaskState::Pending,
            Some("Retry") => TaskState::Retry,
            Some("Failed") => TaskState::Failed,
            Some("Stalled") => TaskState::Stalled,
            Some(_) => TaskState::Unknown,
            None => return Err(malformed()),
        };
        let due_at = timestamp(value.get("due"))?.or(timestamp(status.get("due"))?);
        let attempt = status
            .get("attemptNumber")
            .or_else(|| status.get("failedAttemptNumber"))
            .and_then(Value::as_u64)
            .and_then(|attempt| u32::try_from(attempt).ok());
        let failed_at =
            timestamp(status.get("firstFailedAt"))?.or(timestamp(status.get("failedAt"))?);
        Ok(Self {
            id,
            kind,
            state,
            created_at: timestamp(status.get("createdAt"))?,
            due_at,
            attempt,
            failed_at,
            window_end: timestamp(value.get("windowEnd"))?,
        })
    }
}

async fn load_index_queues(stalwart: &Stalwart) -> AppResult<IndexQueueList> {
    let response = stalwart
        .manage_bounded(
            "x:IndexQueueStatus/get",
            json!({
                "properties": ["index", "partition", "queuedUpdates", "queuedDeletions", "status"]
            }),
        )
        .await?;
    let list = response
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    let mut items = list
        .iter()
        .map(IndexQueueView::from_native)
        .collect::<AppResult<Vec<_>>>()?;
    items.sort_by(|a, b| {
        a.index
            .cmp(&b.index)
            .then_with(|| a.partition.cmp(&b.partition))
    });
    Ok(IndexQueueList { items })
}

impl IndexQueueView {
    fn from_native(value: &Value) -> AppResult<Self> {
        let id = native_text(value, "id", 13)
            .filter(|id| native_id(id))
            .ok_or_else(malformed)?;
        let index = native_text(value, "index", 32)
            .filter(|index| token(index))
            .ok_or_else(malformed)?;
        let status = value
            .get("status")
            .filter(|status| status.is_object())
            .ok_or_else(malformed)?;
        let (state, retry_at) = match status.get("@type").and_then(Value::as_str) {
            Some("Running") => (IndexQueueState::Running, None),
            Some("Failed") => (IndexQueueState::Failed, timestamp(status.get("nextRetry"))?),
            Some(_) => (IndexQueueState::Unknown, None),
            None => return Err(malformed()),
        };
        Ok(Self {
            id,
            index,
            partition: value
                .get("partition")
                .and_then(Value::as_u64)
                .ok_or_else(malformed)?,
            queued_updates: value
                .get("queuedUpdates")
                .and_then(Value::as_u64)
                .ok_or_else(malformed)?,
            queued_deletions: value
                .get("queuedDeletions")
                .and_then(Value::as_u64)
                .ok_or_else(malformed)?,
            state,
            retry_at,
        })
    }
}

#[derive(Clone, Copy)]
struct ReportSpec {
    object: &'static str,
    kind: MailReportKind,
    direction: MailReportDirection,
    metadata: &'static [&'static str],
}

const REPORT_SPECS: [ReportSpec; 5] = [
    ReportSpec {
        object: "DmarcExternalReport",
        kind: MailReportKind::Dmarc,
        direction: MailReportDirection::Received,
        metadata: &["receivedAt", "expiresAt"],
    },
    ReportSpec {
        object: "TlsExternalReport",
        kind: MailReportKind::Tls,
        direction: MailReportDirection::Received,
        metadata: &["receivedAt", "expiresAt"],
    },
    ReportSpec {
        object: "DmarcInternalReport",
        kind: MailReportKind::Dmarc,
        direction: MailReportDirection::Outgoing,
        metadata: &["domain", "createdAt", "deliverAt"],
    },
    ReportSpec {
        object: "TlsInternalReport",
        kind: MailReportKind::Tls,
        direction: MailReportDirection::Outgoing,
        metadata: &["domain", "createdAt", "deliverAt"],
    },
    ReportSpec {
        object: "ArfExternalReport",
        kind: MailReportKind::Arf,
        direction: MailReportDirection::Received,
        metadata: &["receivedAt", "expiresAt"],
    },
];

#[utoipa::path(post, path = "/api/v1/tasks/reports/outgoing/{kind}/{id}/reschedule", tag = "tasks",
    operation_id = "tasks_report_reschedule",
    params(("kind" = MailReportKind, Path, description = "Outgoing DMARC or TLS report kind"),
        ("id" = String, Path, description = "Native outgoing report ID")),
    request_body = ReportRescheduleRequest,
    responses((status = 204, description = "The new report delivery time was read back"),
        (status = 400), (status = 403), (status = 409, body = crate::error::ErrorBody), (status = 502)))]
pub(crate) async fn reschedule_report(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path((kind, id)): Path<(MailReportKind, String)>,
    body: Result<Json<ReportRescheduleRequest>, JsonRejection>,
) -> AppResult<StatusCode> {
    require_manage_server(&op)?;
    let request = action_body(body)?;
    if !native_id(&id) {
        return Err(AppError::invalid(
            "tasks.invalid_request",
            "The report ID is invalid",
        ));
    }
    audit::run(
        &state.db,
        &op,
        "tasks.reports.reschedule",
        &id,
        json!({"kind": kind, "expected_due_at": request.expected_due_at, "due_at": request.due_at}),
        async {
            reschedule_outgoing_report(&state.stalwart, kind, &id, &request, Utc::now()).await?;
            Ok(StatusCode::NO_CONTENT)
        },
    )
    .await
}

async fn reschedule_outgoing_report(
    stalwart: &Stalwart,
    kind: MailReportKind,
    id: &str,
    request: &ReportRescheduleRequest,
    now: DateTime<Utc>,
) -> AppResult<()> {
    let spec = REPORT_SPECS
        .into_iter()
        .find(|spec| spec.kind == kind && spec.direction == MailReportDirection::Outgoing)
        .ok_or_else(|| {
            AppError::conflict(
                "tasks.reports.reschedule_not_allowed",
                "Only outgoing DMARC and TLS reports can be rescheduled",
            )
        })?;
    let due_at = future_due_at(request.due_at, now)?;
    let read = || async {
        fetch_one(stalwart, spec.object, id, spec.metadata)
            .await?
            .as_ref()
            .map(|report| MailReportView::from_metadata(spec, report))
            .transpose()
    };
    let current = read().await?.ok_or_else(stale_schedule)?;
    if current.due_at != Some(request.expected_due_at) {
        return Err(stale_schedule());
    }
    let mut intended = current.clone();
    intended.due_at = Some(due_at);
    let write = stalwart
        .manage_set(spec.object, schedule_patch(id, "deliverAt", due_at))
        .await;
    confirm_reschedule(write, &current, &intended, read()).await?;
    Ok(())
}

#[utoipa::path(post, path = "/api/v1/tasks/reports/incoming/{kind}/{id}/delete", tag = "tasks",
    operation_id = "tasks_report_delete",
    params(("kind" = MailReportKind, Path, description = "Incoming DMARC or TLS report kind"),
        ("id" = String, Path, description = "Native incoming report ID")),
    request_body = ReportDeleteRequest,
    responses((status = 204, description = "The exact incoming report was destroyed and its absence read back"),
        (status = 400), (status = 403), (status = 409, body = crate::error::ErrorBody), (status = 502)))]
pub(crate) async fn delete_incoming_report(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path((kind, id)): Path<(MailReportKind, String)>,
    body: Result<Json<ReportDeleteRequest>, JsonRejection>,
) -> AppResult<StatusCode> {
    require_manage_server(&op)?;
    let request = action_body(body)?;
    if !native_id(&id) {
        return Err(AppError::invalid(
            "tasks.invalid_request",
            "The report ID is invalid",
        ));
    }
    audit::run(
        &state.db,
        &op,
        "tasks.reports.delete",
        &id,
        json!({"kind": kind, "expected_stored_at": request.expected_stored_at}),
        async {
            delete_incoming_report_exact(&state.stalwart, kind, &id, &request).await?;
            Ok(StatusCode::NO_CONTENT)
        },
    )
    .await
}

async fn delete_incoming_report_exact(
    stalwart: &Stalwart,
    kind: MailReportKind,
    id: &str,
    request: &ReportDeleteRequest,
) -> AppResult<()> {
    if !matches!(kind, MailReportKind::Dmarc | MailReportKind::Tls) {
        return Err(delete_not_allowed());
    }
    let spec = REPORT_SPECS
        .into_iter()
        .find(|spec| spec.kind == kind && spec.direction == MailReportDirection::Received)
        .ok_or_else(delete_not_allowed)?;
    let read = || async {
        fetch_one(stalwart, spec.object, id, spec.metadata)
            .await?
            .as_ref()
            .map(|report| MailReportView::from_metadata(spec, report))
            .transpose()
    };
    let current = read().await?.ok_or_else(stale_schedule)?;
    if current.id != id || current.stored_at != Some(request.expected_stored_at) {
        return Err(stale_schedule());
    }
    let write = stalwart
        .manage_set(spec.object, json!({ "destroy": [id] }))
        .await;
    confirm_delete(write, &current, read()).await
}

async fn confirm_delete(
    write: AppResult<Value>,
    before: &MailReportView,
    readback: impl Future<Output = AppResult<Option<MailReportView>>>,
) -> AppResult<()> {
    let after = readback.await.map_err(|_| delete_unknown())?;
    match (write, after) {
        (Ok(_), None) => Ok(()),
        (Err(_), None) => Err(delete_not_attributed()),
        (Ok(_), Some(_)) => Err(delete_unconfirmed()),
        (Err(error), Some(current)) if &current == before => Err(error),
        (Err(_), Some(_)) => Err(delete_unknown()),
    }
}

async fn load_reports(stalwart: &Stalwart, source: MailReportSource) -> AppResult<MailReportList> {
    let mut total = 0u64;
    let mut items = Vec::new();
    let mut sources = Vec::new();
    for spec in REPORT_SPECS {
        if !source.includes(spec.kind) {
            continue;
        }
        match load_report_source(stalwart, spec).await {
            Ok((rows, source_total)) => {
                let returned = u64::try_from(rows.len()).map_err(|_| malformed())?;
                total = total.saturating_add(source_total);
                sources.push(MailReportSourceView {
                    kind: spec.kind,
                    direction: spec.direction,
                    total: Some(source_total),
                    returned,
                    bounded: source_total > returned,
                    state: if source_total == 0 {
                        MailReportSourceState::Empty
                    } else {
                        MailReportSourceState::Ready
                    },
                });
                items.extend(rows);
            }
            Err(error) if source == MailReportSource::All && spec.kind == MailReportKind::Arf => {
                tracing::warn!(error = %error, "incoming ARF report inventory is unavailable");
                sources.push(MailReportSourceView {
                    kind: spec.kind,
                    direction: spec.direction,
                    total: None,
                    returned: 0,
                    bounded: false,
                    state: MailReportSourceState::Unavailable,
                });
            }
            Err(error) => return Err(error),
        }
    }
    Ok(MailReportList {
        total: sources
            .iter()
            .all(|source| source.total.is_some())
            .then_some(total),
        items,
        sources,
    })
}

async fn load_report_source(
    stalwart: &Stalwart,
    spec: ReportSpec,
) -> AppResult<(Vec<MailReportView>, u64)> {
    let (ids, total) = query_ids(
        stalwart,
        spec.object,
        REPORT_LIMIT,
        json!([{ "property": "id", "isAscending": false }]),
    )
    .await?;
    if ids.is_empty() {
        return Ok((Vec::new(), total));
    }
    let mut rows = load_report_metadata(stalwart, spec, &ids).await?;
    if spec.kind != MailReportKind::Arf {
        enrich_report_summaries(stalwart, spec, &ids, &mut rows).await;
    }
    Ok((rows, total))
}

async fn load_report_metadata(
    stalwart: &Stalwart,
    spec: ReportSpec,
    ids: &[String],
) -> AppResult<Vec<MailReportView>> {
    let response = stalwart
        .manage_bounded(
            &format!("x:{}/get", spec.object),
            json!({ "ids": ids, "properties": spec.metadata }),
        )
        .await?;
    let list = response
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    if list.len() > ids.len() {
        return Err(malformed());
    }
    let mut by_id = HashMap::new();
    for item in list {
        let row = MailReportView::from_metadata(spec, item)?;
        if !ids.iter().any(|id| id == &row.id) || by_id.insert(row.id.clone(), row).is_some() {
            return Err(malformed());
        }
    }
    Ok(ids
        .iter()
        .filter_map(|id| by_id.remove(id))
        .collect::<Vec<_>>())
}

impl MailReportView {
    fn from_metadata(spec: ReportSpec, value: &Value) -> AppResult<Self> {
        let id = native_text(value, "id", 13)
            .filter(|id| native_id(id))
            .ok_or_else(malformed)?;
        let (domain, stored_at, due_at) = match spec.direction {
            MailReportDirection::Received => (
                None,
                required_timestamp(value.get("receivedAt"))?,
                required_timestamp(value.get("expiresAt"))?,
            ),
            MailReportDirection::Outgoing => (
                native_text(value, "domain", 253).filter(|domain| valid_domain(domain)),
                required_timestamp(value.get("createdAt"))?,
                required_timestamp(value.get("deliverAt"))?,
            ),
        };
        Ok(Self {
            id,
            kind: spec.kind,
            direction: spec.direction,
            domain,
            domains: Vec::new(),
            organization: None,
            report_id: None,
            period_start: None,
            period_end: None,
            stored_at: Some(stored_at),
            due_at: Some(due_at),
            record_count: None,
            policy_count: None,
            successful_sessions: None,
            failed_sessions: None,
            summary_available: false,
        })
    }
}

async fn enrich_report_summaries(
    stalwart: &Stalwart,
    spec: ReportSpec,
    ids: &[String],
    rows: &mut [MailReportView],
) {
    let Ok(response) = stalwart
        .manage_bounded_with_limit(
            &format!("x:{}/get", spec.object),
            json!({ "ids": ids, "properties": ["report"] }),
            REPORT_BYTES,
        )
        .await
    else {
        return;
    };
    let Some(list) = response.get("list").and_then(Value::as_array) else {
        return;
    };
    for item in list {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(report) = item.get("report").filter(|report| report.is_object()) else {
            continue;
        };
        let Some(position) = rows.iter().position(|row| row.id == id) else {
            continue;
        };
        summary_into(spec.kind, report, &mut rows[position]);
    }
}

fn summary_into(kind: MailReportKind, report: &Value, row: &mut MailReportView) {
    let mut usable = false;
    if let Some(name) = report
        .get("orgName")
        .or_else(|| report.get("organizationName"))
        .and_then(Value::as_str)
        .filter(|name| name.chars().count() <= 128)
    {
        row.organization = Some(name.to_owned());
        usable = true;
    }
    if let Some(id) = report
        .get("reportId")
        .and_then(Value::as_str)
        .filter(|id| id.chars().count() <= 128)
    {
        row.report_id = Some(id.to_owned());
        usable = true;
    }
    row.period_start = timestamp(report.get("dateRangeStart")).ok().flatten();
    row.period_end = timestamp(report.get("dateRangeEnd")).ok().flatten();
    usable |= row.period_start.is_some() || row.period_end.is_some();
    match kind {
        MailReportKind::Dmarc => {
            if let Some(domain) = report
                .get("policyDomain")
                .and_then(Value::as_str)
                .filter(|domain| valid_domain(domain))
            {
                row.domain = Some(domain.to_owned());
                usable = true;
            }
            if let Some(records) = report.get("records").and_then(Value::as_array) {
                row.record_count = u64::try_from(records.len()).ok();
                usable = true;
            }
        }
        MailReportKind::Tls => {
            if let Some(policies) = report.get("policies").and_then(Value::as_array) {
                row.policy_count = u64::try_from(policies.len()).ok();
                usable = true;
                // An empty policy list has no observed counters; only a present policy
                // can contribute an explicit zero to the aggregate.
                let mut successful = (!policies.is_empty()).then_some(0u64);
                let mut failed = (!policies.is_empty()).then_some(0u64);
                for policy in policies {
                    if let Some(domain) = policy
                        .get("policyDomain")
                        .and_then(Value::as_str)
                        .filter(|domain| valid_domain(domain))
                        && row.domains.len() < 20
                        && !row.domains.iter().any(|known| known == domain)
                    {
                        row.domains.push(domain.to_owned());
                    }
                    successful = add_counter(successful, policy.get("totalSuccessfulSessions"));
                    failed = add_counter(failed, policy.get("totalFailedSessions"));
                }
                row.successful_sessions = successful;
                row.failed_sessions = failed;
            }
        }
        // ARF inventory never reads the feedback body, so there is no summary to project.
        MailReportKind::Arf => {}
    }
    row.summary_available = usable;
}

/// Aggregate one report counter. A missing or mistyped policy counter makes the whole
/// per-counter total unknown; an explicitly observed zero stays zero.
fn add_counter(total: Option<u64>, value: Option<&Value>) -> Option<u64> {
    let total = total?;
    let value = value?.as_u64()?;
    Some(total.saturating_add(value))
}

fn native_text(value: &Value, key: &str, max: usize) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| text.chars().count() <= max)
        .map(str::to_owned)
}

fn required_timestamp(value: Option<&Value>) -> AppResult<DateTime<Utc>> {
    timestamp(value)?.ok_or_else(malformed)
}

fn timestamp(value: Option<&Value>) -> AppResult<Option<DateTime<Utc>>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if value.len() <= 64 => Ok(Some(
            DateTime::parse_from_rfc3339(value)
                .map_err(|_| malformed())?
                .with_timezone(&Utc),
        )),
        _ => Err(malformed()),
    }
}

fn token(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn valid_domain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && !value.starts_with('.')
        && !value.ends_with('.')
        && !value.contains("..")
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-' || byte == b'_'
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::routing::post;
    use std::collections::VecDeque;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    async fn fixture_with_requests(
        responses: Vec<Value>,
    ) -> (
        Stalwart,
        Arc<Mutex<Vec<String>>>,
        Arc<Mutex<Vec<Value>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let responses = Arc::new(Mutex::new(VecDeque::from(responses)));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = calls.clone();
        let captured_requests = requests.clone();
        let router = Router::new().route(
            "/jmap/",
            post(move |Json(request): Json<Value>| {
                let responses = responses.clone();
                let captured = captured.clone();
                let captured_requests = captured_requests.clone();
                async move {
                    let call = request["methodCalls"][0].clone();
                    let method = call[0].as_str().unwrap().to_owned();
                    captured.lock().await.push(method.clone());
                    captured_requests.lock().await.push(call);
                    let response = responses.lock().await.pop_front().unwrap();
                    let method_responses = match response.get("@error") {
                        Some(error) => json!([["error", error, "0"]]),
                        None => json!([[method, response, "0"]]),
                    };
                    Json(json!({"methodResponses": method_responses}))
                }
            }),
        );
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut settings = crate::config::test_settings().stalwart;
        settings.base_url = format!("http://{address}").parse().unwrap();
        (Stalwart::new(&settings).unwrap(), calls, requests, task)
    }

    async fn fixture(
        responses: Vec<Value>,
    ) -> (
        Stalwart,
        Arc<Mutex<Vec<String>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let (stalwart, calls, _requests, task) = fixture_with_requests(responses).await;
        (stalwart, calls, task)
    }

    fn task() -> Value {
        json!({
            "id": "b",
            "@type": "DmarcReportWindow",
            "due": "2026-01-02T00:05:00Z",
            "windowEnd": "2026-01-02T00:00:00Z",
            "status": {
                "@type": "Retry",
                "createdAt": "2026-01-01T00:00:00Z",
                "due": "2026-01-02T00:05:00Z",
                "attemptNumber": 3,
                "firstFailedAt": "2026-01-01T01:00:00Z",
                "failureReason": "SMTP relay rejected sender@example.net from 192.0.2.77"
            }
        })
    }

    fn index() -> Value {
        json!({
            "id": "c",
            "index": "email",
            "partition": 0,
            "queuedUpdates": 4,
            "queuedDeletions": 1,
            "status": {"@type": "Failed", "reason": "index worker failed for user@example.org at 198.51.100.7", "nextRetry": "2026-01-02T00:00:00Z"}
        })
    }

    fn dmarc_report() -> Value {
        json!({
            "id": "b",
            "receivedAt": "2026-01-01T00:00:00Z",
            "expiresAt": "2026-01-31T00:00:00Z",
            "report": {
                "orgName": "Example Reports",
                "email": "reports@example.net",
                "extraContactInfo": "abuse@example.net",
                "reportId": "report-1",
                "dateRangeStart": "2025-12-31T00:00:00Z",
                "dateRangeEnd": "2026-01-01T00:00:00Z",
                "policyDomain": "example.com",
                "records": [
                    {
                        "sourceIp": "192.0.2.10",
                        "envelopeFrom": "sender@example.com",
                        "headerFrom": "example.com",
                        "dkimResults": [{"domain": "example.com", "selector": "mail"}]
                    }
                ]
            },
            "from": "reports@example.net",
            "to": ["dmarc@example.com"],
            "subject": "Report domain: example.com",
        })
    }

    /// Native ARF metadata plus the private feedback fields the panel must never request.
    fn arf_report() -> Value {
        json!({
            "id": "b",
            "receivedAt": "2026-01-01T00:00:00Z",
            "expiresAt": "2026-01-31T00:00:00Z",
            "report": {
                "sourceIp": "192.0.2.20",
                "originalMailFrom": "sender@example.com",
                "reportedDomains": ["example.com"],
                "authenticationResults": ["dmarc=fail"]
            },
            "from": "arf@example.net",
            "subject": "Feedback report",
            "to": ["arf@example.com"],
        })
    }

    #[tokio::test]
    async fn task_rows_keep_scheduling_and_drop_native_extras() {
        let (stalwart, calls, _task) = fixture(vec![
            json!({"position": 0, "total": 1, "ids": ["b"]}),
            json!({"list": [task()], "notFound": []}),
        ])
        .await;
        let list = load_tasks(&stalwart).await.unwrap();
        assert_eq!(list.total, 1);
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].kind, "DmarcReportWindow");
        assert_eq!(list.items[0].state, TaskState::Retry);
        assert_eq!(list.items[0].attempt, Some(3));
        let serialized = serde_json::to_string(&list.items[0]).unwrap();
        for forbidden in ["sender@example.net", "192.0.2.77", "SMTP relay rejected"] {
            assert!(
                !serialized.contains(forbidden),
                "{forbidden} leaked into {serialized}"
            );
        }
        assert_eq!(
            calls.lock().await.as_slice(),
            ["x:Task/query", "x:Task/get"]
        );
    }

    fn store_task() -> Value {
        json!({
            "id": "b",
            "@type": "StoreMaintenance",
            "maintenanceType": "resetRateLimiters",
            "due": "2026-01-02T00:05:00Z",
            "status": {
                "@type": "Pending",
                "createdAt": "2026-01-01T00:00:00Z",
                "due": "2026-01-02T00:05:00Z"
            }
        })
    }

    fn rescheduled_task(due: &str) -> Value {
        let mut value = store_task();
        value["due"] = json!(due);
        value["status"]["due"] = json!(due);
        value
    }

    fn operator(role: crate::auth::Role) -> Operator {
        Operator {
            user_id: 1,
            login: "operator".into(),
            name: "Operator".into(),
            role,
            delegation: None,
            csrf_token: String::new(),
            ip: None,
        }
    }

    #[test]
    fn reschedule_patches_the_existing_status_due_path() {
        let due = "2030-01-01T00:00:00Z".parse().unwrap();
        let patch = schedule_patch("b", "status/due", due);
        assert_eq!(
            patch,
            json!({"update": {"b": {"status/due": "2030-01-01T00:00:00Z"}}})
        );
    }

    fn outgoing_report(due: &str) -> Value {
        json!({
            "id": "b",
            "domain": "example.org",
            "createdAt": "2026-01-01T00:00:00Z",
            "deliverAt": due
        })
    }

    const CURRENT_REPORT_DUE: &str = "2026-02-01T00:00:00Z";
    const NEW_REPORT_DUE: &str = "2026-02-02T00:00:00Z";
    const RECEIVED_REPORT_AT: &str = "2026-01-01T00:00:00Z";

    fn report_schedule() -> ReportRescheduleRequest {
        ReportRescheduleRequest {
            expected_due_at: CURRENT_REPORT_DUE.parse().unwrap(),
            due_at: NEW_REPORT_DUE.parse().unwrap(),
        }
    }

    fn report_delete() -> ReportDeleteRequest {
        ReportDeleteRequest {
            expected_stored_at: RECEIVED_REPORT_AT.parse().unwrap(),
        }
    }

    #[tokio::test]
    async fn outgoing_report_reschedule_patches_only_deliver_at_and_reads_back() {
        for (kind, object) in [
            (MailReportKind::Dmarc, "DmarcInternalReport"),
            (MailReportKind::Tls, "TlsInternalReport"),
        ] {
            let (stalwart, _, requests, _task) = fixture_with_requests(vec![
                json!({"list": [outgoing_report(CURRENT_REPORT_DUE)], "notFound": []}),
                json!({"updated": {"b": null}}),
                json!({"list": [outgoing_report(NEW_REPORT_DUE)], "notFound": []}),
            ])
            .await;
            let schedule = report_schedule();
            reschedule_outgoing_report(&stalwart, kind, "b", &schedule, schedule.expected_due_at)
                .await
                .unwrap();
            let get = json!([format!("x:{object}/get"), {
                "ids": ["b"], "properties": ["domain", "createdAt", "deliverAt"]
            }, "0"]);
            assert_eq!(
                requests.lock().await.as_slice(),
                [
                    get.clone(),
                    json!([format!("x:{object}/set"), {
                        "update": {"b": {"deliverAt": NEW_REPORT_DUE}}
                    }, "0"]),
                    get
                ]
            );
        }
    }

    #[tokio::test]
    async fn outgoing_report_reschedule_rejects_stale_and_non_outgoing_targets() {
        let (stalwart, calls, _task) = fixture(vec![
            json!({"list": [outgoing_report(NEW_REPORT_DUE)], "notFound": []}),
            json!({"list": [], "notFound": ["b"]}),
        ])
        .await;
        let schedule = report_schedule();
        for (kind, now, expected) in [
            (
                MailReportKind::Arf,
                schedule.expected_due_at,
                "tasks.reports.reschedule_not_allowed",
            ),
            (MailReportKind::Dmarc, schedule.due_at, "tasks.due_at"),
            (
                MailReportKind::Dmarc,
                schedule.expected_due_at,
                "tasks.stale",
            ),
            (MailReportKind::Tls, schedule.expected_due_at, "tasks.stale"),
        ] {
            let error = reschedule_outgoing_report(&stalwart, kind, "b", &schedule, now)
                .await
                .unwrap_err();
            assert_eq!(error.code(), expected);
        }
        assert_eq!(
            calls.lock().await.as_slice(),
            ["x:DmarcInternalReport/get", "x:TlsInternalReport/get"]
        );
    }

    #[tokio::test]
    async fn outgoing_report_reschedule_does_not_confirm_a_changed_or_missing_readback() {
        for (readback, code) in [
            (
                json!({"list": [], "notFound": ["b"]}),
                "tasks.reschedule_unknown",
            ),
            (
                json!({"list": [outgoing_report(CURRENT_REPORT_DUE)], "notFound": []}),
                "tasks.reschedule_unconfirmed",
            ),
        ] {
            let (stalwart, _, _task) = fixture(vec![
                json!({"list": [outgoing_report(CURRENT_REPORT_DUE)], "notFound": []}),
                json!({"updated": {"b": null}}),
                readback,
            ])
            .await;
            let schedule = report_schedule();
            let result = reschedule_outgoing_report(
                &stalwart,
                MailReportKind::Tls,
                "b",
                &schedule,
                schedule.expected_due_at,
            )
            .await;
            assert_eq!(result.unwrap_err().code(), code);
        }
    }

    #[tokio::test]
    async fn incoming_report_delete_checks_the_exact_summary_and_reads_absence() {
        for (kind, object) in [
            (MailReportKind::Dmarc, "DmarcExternalReport"),
            (MailReportKind::Tls, "TlsExternalReport"),
        ] {
            let (stalwart, _, requests, _task) = fixture_with_requests(vec![
                json!({"list": [dmarc_report()], "notFound": []}),
                json!({"destroyed": ["b"]}),
                json!({"list": [], "notFound": ["b"]}),
            ])
            .await;
            delete_incoming_report_exact(&stalwart, kind, "b", &report_delete())
                .await
                .unwrap();
            let get = json!([format!("x:{object}/get"), {
                "ids": ["b"], "properties": ["receivedAt", "expiresAt"]
            }, "0"]);
            assert_eq!(
                requests.lock().await.as_slice(),
                [
                    get.clone(),
                    json!([format!("x:{object}/set"), {"destroy": ["b"]}, "0"]),
                    get
                ]
            );
        }
    }

    #[tokio::test]
    async fn incoming_report_delete_rejects_arf_stale_and_mismatched_reports() {
        let (stalwart, calls, _task) = fixture(Vec::new()).await;
        let error =
            delete_incoming_report_exact(&stalwart, MailReportKind::Arf, "b", &report_delete())
                .await
                .unwrap_err();
        assert_eq!(error.code(), "tasks.reports.delete_not_allowed");
        assert!(calls.lock().await.is_empty());

        let (stalwart, calls, _task) = fixture(vec![json!({"list": [], "notFound": ["b"]})]).await;
        let error =
            delete_incoming_report_exact(&stalwart, MailReportKind::Dmarc, "b", &report_delete())
                .await
                .unwrap_err();
        assert_eq!(error.code(), "tasks.stale");
        assert_eq!(calls.lock().await.as_slice(), ["x:DmarcExternalReport/get"]);

        let mut changed = dmarc_report();
        changed["receivedAt"] = json!("2026-01-02T00:00:00Z");
        let (stalwart, calls, _task) =
            fixture(vec![json!({"list": [changed], "notFound": []})]).await;
        let error =
            delete_incoming_report_exact(&stalwart, MailReportKind::Dmarc, "b", &report_delete())
                .await
                .unwrap_err();
        assert_eq!(error.code(), "tasks.stale");
        assert_eq!(calls.lock().await.as_slice(), ["x:DmarcExternalReport/get"]);

        let (stalwart, calls, _task) =
            fixture(vec![json!({"list": [dmarc_report()], "notFound": ["b"]})]).await;
        let error =
            delete_incoming_report_exact(&stalwart, MailReportKind::Dmarc, "b", &report_delete())
                .await
                .unwrap_err();
        assert_eq!(error.code(), "stalwart.unavailable");
        assert_eq!(calls.lock().await.as_slice(), ["x:DmarcExternalReport/get"]);
    }

    #[tokio::test]
    async fn incoming_report_delete_requires_confirmed_absence() {
        let present = json!({"list": [dmarc_report()], "notFound": []});
        for (responses, code) in [
            (
                vec![
                    present.clone(),
                    json!({"destroyed": ["b"]}),
                    present.clone(),
                ],
                "tasks.reports.delete_unconfirmed",
            ),
            (
                vec![present.clone(), json!({"destroyed": ["b"]}), json!({})],
                "tasks.reports.delete_unknown",
            ),
            (
                vec![
                    present.clone(),
                    json!({"notDestroyed": {"b": {"type": "conflict"}}}),
                    present.clone(),
                ],
                "stalwart.rejected",
            ),
            (
                vec![
                    present.clone(),
                    json!({"notDestroyed": {"b": {"type": "conflict"}}}),
                    json!({}),
                ],
                "tasks.reports.delete_unknown",
            ),
            (
                vec![
                    present,
                    json!({"@error": {"type": "serverFail"}}),
                    json!({"list": [], "notFound": ["b"]}),
                ],
                "tasks.reports.delete_not_attributed",
            ),
        ] {
            let (stalwart, calls, _task) = fixture(responses).await;
            let error = delete_incoming_report_exact(
                &stalwart,
                MailReportKind::Dmarc,
                "b",
                &report_delete(),
            )
            .await
            .unwrap_err();
            assert_eq!(error.code(), code);
            assert_eq!(
                calls.lock().await.as_slice(),
                [
                    "x:DmarcExternalReport/get",
                    "x:DmarcExternalReport/set",
                    "x:DmarcExternalReport/get"
                ]
            );
        }
    }

    #[tokio::test]
    async fn delete_incoming_report_route_requires_manage_server() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt as _;

        for role in [
            crate::auth::Role::Observer,
            crate::auth::Role::Operator,
            crate::auth::Role::MailSupport,
            crate::auth::Role::ServerAdmin,
        ] {
            let app = router().with_state(route_state());
            let mut request = Request::builder()
                .method("POST")
                .uri("/tasks/reports/incoming/dmarc/b/delete")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"expected_stored_at":"2026-01-01T00:00:00Z"}"#,
                ))
                .unwrap();
            crate::auth::api_token::authorize(&mut request, operator(role));
            let response = app.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{role:?}");
        }
    }

    fn route_state() -> Arc<AdminState> {
        let settings = crate::config::test_settings();
        let stalwart = Stalwart::new(&settings.stalwart).unwrap();
        let metrics = crate::metrics::Metrics::new(
            &settings.stalwart.metrics,
            &settings.stalwart,
            stalwart.clone(),
        )
        .unwrap();
        let db = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy_with(sqlx::postgres::PgConnectOptions::new());
        Arc::new(AdminState {
            stalwart,
            directory: crate::directory::Directory::default(),
            metrics: Arc::new(metrics),
            local_admin: None,
            sso: None,
            login_limiter: Default::default(),
            db,
            settings,
        })
    }

    #[test]
    fn task_reschedule_is_manage_server_and_named_for_audit() {
        assert_eq!(RESCHEDULE_AUDIT_ACTION, "tasks.reschedule");
        assert!(require_manage_server(&operator(crate::auth::Role::Admin)).is_ok());
        for role in [
            crate::auth::Role::Observer,
            crate::auth::Role::Operator,
            crate::auth::Role::MailSupport,
            crate::auth::Role::ServerAdmin,
        ] {
            assert_eq!(
                require_manage_server(&operator(role)).unwrap_err().code(),
                "auth.forbidden",
                "{role:?}"
            );
        }
    }

    #[tokio::test]
    async fn reschedule_rejects_unsupported_state_and_past_due() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let (stalwart, calls, _task) = fixture(Vec::new()).await;
        let mut expected = TaskView::from_native(&store_task()).unwrap();
        expected.state = TaskState::Failed;
        let request = TaskRescheduleRequest {
            expected,
            due_at: DateTime::from_timestamp(2_000_000_000, 0).unwrap(),
        };
        let error = reschedule_exact(&stalwart, "b", &request, now)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "tasks.reschedule_not_allowed");
        assert!(calls.lock().await.is_empty());

        let request = TaskRescheduleRequest {
            expected: TaskView::from_native(&store_task()).unwrap(),
            due_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
        };
        let error = reschedule_exact(&stalwart, "b", &request, now)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "tasks.due_at");
        assert!(calls.lock().await.is_empty());
    }

    #[tokio::test]
    async fn reschedule_rejects_an_unproven_task_kind() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let (stalwart, calls, _task) = fixture(Vec::new()).await;
        let request = TaskRescheduleRequest {
            expected: TaskView::from_native(&task()).unwrap(),
            due_at: DateTime::from_timestamp(2_000_000_000, 0).unwrap(),
        };
        let error = reschedule_exact(&stalwart, "b", &request, now)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "tasks.reschedule_not_allowed");
        assert!(calls.lock().await.is_empty());
    }

    #[tokio::test]
    async fn reschedule_preserves_timestamps_and_state() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let due = DateTime::from_timestamp(2_000_000_000, 0).unwrap();
        let due_text = due.to_rfc3339_opts(SecondsFormat::Secs, true);
        let (stalwart, calls, _task) = fixture(vec![
            json!({"list": [store_task()], "notFound": []}),
            json!({"updated": {"b": null}}),
            json!({"list": [rescheduled_task(&due_text)], "notFound": []}),
        ])
        .await;
        let request = TaskRescheduleRequest {
            expected: TaskView::from_native(&store_task()).unwrap(),
            due_at: due,
        };
        let updated = reschedule_exact(&stalwart, "b", &request, now)
            .await
            .unwrap();
        assert_eq!(updated.state, TaskState::Pending);
        assert_eq!(updated.created_at, request.expected.created_at);
        assert_eq!(updated.attempt, request.expected.attempt);
        assert_eq!(updated.failed_at, request.expected.failed_at);
        assert_eq!(updated.window_end, request.expected.window_end);
        assert_eq!(
            updated.due_at.map(|at| at.timestamp()),
            Some(due.timestamp())
        );
        assert_eq!(
            calls.lock().await.as_slice(),
            ["x:Task/get", "x:Task/set", "x:Task/get"]
        );
    }

    #[tokio::test]
    async fn reschedule_rejects_a_stale_target_before_writing() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let due = DateTime::from_timestamp(2_000_000_000, 0).unwrap();
        let (stalwart, calls, _task) =
            fixture(vec![json!({"list": [store_task()], "notFound": []})]).await;
        let mut expected = TaskView::from_native(&store_task()).unwrap();
        expected.attempt = Some(4);
        let request = TaskRescheduleRequest {
            expected,
            due_at: due,
        };
        let error = reschedule_exact(&stalwart, "b", &request, now)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "tasks.stale");
        assert_eq!(calls.lock().await.as_slice(), ["x:Task/get"]);
    }

    #[tokio::test]
    async fn reschedule_recovers_an_applied_write_after_transport_error() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let due = DateTime::from_timestamp(2_000_000_000, 0).unwrap();
        let due_text = due.to_rfc3339_opts(SecondsFormat::Secs, true);
        let (stalwart, _calls, _task) = fixture(vec![
            json!({"list": [store_task()], "notFound": []}),
            json!({"type": "serverFail"}),
            json!({"list": [rescheduled_task(&due_text)], "notFound": []}),
        ])
        .await;
        let request = TaskRescheduleRequest {
            expected: TaskView::from_native(&store_task()).unwrap(),
            due_at: due,
        };
        let updated = reschedule_exact(&stalwart, "b", &request, now)
            .await
            .unwrap();
        assert_eq!(
            updated.due_at.map(|at| at.timestamp()),
            Some(due.timestamp())
        );
    }

    #[tokio::test]
    async fn reschedule_returns_the_original_error_when_the_task_is_unchanged() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let due = DateTime::from_timestamp(2_000_000_000, 0).unwrap();
        let (stalwart, calls, _task) = fixture(vec![
            json!({"list": [store_task()], "notFound": []}),
            json!({"type": "serverFail"}),
            json!({"list": [store_task()], "notFound": []}),
        ])
        .await;
        let request = TaskRescheduleRequest {
            expected: TaskView::from_native(&store_task()).unwrap(),
            due_at: due,
        };
        let error = reschedule_exact(&stalwart, "b", &request, now)
            .await
            .unwrap_err();
        assert_ne!(error.code(), "tasks.reschedule_unknown");
        assert_eq!(
            calls.lock().await.as_slice(),
            ["x:Task/get", "x:Task/set", "x:Task/get"]
        );
    }

    #[tokio::test]
    async fn reschedule_reports_an_unknown_after_a_different_readback() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let due = DateTime::from_timestamp(2_000_000_000, 0).unwrap();
        let (stalwart, _calls, _task) = fixture(vec![
            json!({"list": [store_task()], "notFound": []}),
            json!({"type": "serverFail"}),
            json!({"list": [rescheduled_task("2031-01-01T00:00:00Z")], "notFound": []}),
        ])
        .await;
        let request = TaskRescheduleRequest {
            expected: TaskView::from_native(&store_task()).unwrap(),
            due_at: due,
        };
        let error = reschedule_exact(&stalwart, "b", &request, now)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "tasks.reschedule_unknown");
    }

    #[tokio::test]
    async fn empty_task_and_index_responses_stay_empty() {
        let (stalwart, calls, _task) = fixture(vec![
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"list": []}),
        ])
        .await;
        let tasks = load_tasks(&stalwart).await.unwrap();
        assert_eq!(tasks.total, 0);
        assert!(tasks.items.is_empty());
        assert_eq!(calls.lock().await.as_slice(), ["x:Task/query"]);

        let (stalwart, _calls, _task) = fixture(vec![json!({"list": []})]).await;
        let index = load_index_queues(&stalwart).await.unwrap();
        assert!(index.items.is_empty());
    }

    #[tokio::test]
    async fn index_queue_rows_keep_failure_state() {
        let (stalwart, _calls, _task) = fixture(vec![json!({"list": [index()]})]).await;
        let list = load_index_queues(&stalwart).await.unwrap();
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].index, "email");
        assert_eq!(list.items[0].queued_updates, 4);
        assert_eq!(list.items[0].queued_deletions, 1);
        assert_eq!(list.items[0].state, IndexQueueState::Failed);
        let serialized = serde_json::to_string(&list.items[0]).unwrap();
        for forbidden in ["user@example.org", "198.51.100.7", "index worker failed"] {
            assert!(
                !serialized.contains(forbidden),
                "{forbidden} leaked into {serialized}"
            );
        }
    }

    #[tokio::test]
    async fn reports_project_aggregates_without_addresses_or_bodies() {
        let (stalwart, _calls, _task) = fixture(vec![
            json!({"position": 0, "total": 1, "ids": ["b"]}),
            json!({"list": [{"id": "b", "receivedAt": "2026-01-01T00:00:00Z", "expiresAt": "2026-01-31T00:00:00Z"}]}),
            json!({"list": [{"id": "b", "report": dmarc_report()["report"].clone()}]}),
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"position": 0, "total": 0, "ids": []}),
        ])
        .await;
        let list = load_reports(&stalwart, MailReportSource::All)
            .await
            .unwrap();
        assert_eq!(list.total, Some(1));
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.sources.len(), 5);
        assert_eq!(
            list.sources.last().map(|source| source.state),
            Some(MailReportSourceState::Empty)
        );
        let row = &list.items[0];
        assert_eq!(row.kind, MailReportKind::Dmarc);
        assert_eq!(row.direction, MailReportDirection::Received);
        assert_eq!(row.domain.as_deref(), Some("example.com"));
        assert_eq!(row.organization.as_deref(), Some("Example Reports"));
        assert_eq!(row.record_count, Some(1));
        assert!(row.summary_available);
        let json = serde_json::to_string(row).unwrap();
        for forbidden in [
            "192.0.2.10",
            "sender@example.com",
            "reports@example.net",
            "abuse@example.net",
            "Report domain",
        ] {
            assert!(!json.contains(forbidden), "{forbidden} leaked into {json}");
        }
    }

    #[tokio::test]
    async fn arf_inventory_requests_only_receive_and_expiry_metadata() {
        let (stalwart, calls, requests, _task) = fixture_with_requests(vec![
            json!({"position": 0, "total": 1, "ids": ["b"]}),
            json!({"list": [arf_report()]}),
        ])
        .await;
        let list = load_reports(&stalwart, MailReportSource::Arf)
            .await
            .unwrap();
        assert_eq!(list.total, Some(1));
        assert_eq!(list.items.len(), 1);
        let row = &list.items[0];
        assert_eq!(row.kind, MailReportKind::Arf);
        assert_eq!(row.direction, MailReportDirection::Received);
        assert_eq!(
            row.stored_at.unwrap().to_rfc3339(),
            "2026-01-01T00:00:00+00:00"
        );
        assert_eq!(
            row.due_at.unwrap().to_rfc3339(),
            "2026-01-31T00:00:00+00:00"
        );
        assert!(!row.summary_available);
        assert_eq!(list.sources.len(), 1);
        assert_eq!(list.sources[0].kind, MailReportKind::Arf);
        assert_eq!(list.sources[0].state, MailReportSourceState::Ready);
        assert_eq!(list.sources[0].total, Some(1));
        assert_eq!(list.sources[0].returned, 1);
        assert!(!list.sources[0].bounded);

        let serialized = serde_json::to_string(row).unwrap();
        for forbidden in [
            "192.0.2.20",
            "sender@example.com",
            "arf@example.net",
            "arf@example.com",
            "Feedback report",
            "dmarc=fail",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "{forbidden} leaked into {serialized}"
            );
        }

        assert_eq!(
            calls.lock().await.as_slice(),
            ["x:ArfExternalReport/query", "x:ArfExternalReport/get"]
        );
        let requests = requests.lock().await;
        assert_eq!(
            requests[0][1],
            json!({
                "filter": {},
                "calculateTotal": true,
                "limit": REPORT_LIMIT,
                "position": 0,
                "sort": [{"property": "id", "isAscending": false}],
            })
        );
        assert_eq!(
            requests[1][1],
            json!({"ids": ["b"], "properties": ["receivedAt", "expiresAt"]})
        );
        let requested = requests[1][1].to_string();
        for forbidden in ["report", "from", "subject", "to"] {
            assert!(
                !requested.contains(&format!("\"{forbidden}\"")),
                "ARF requested {forbidden}: {requested}"
            );
        }
    }

    #[tokio::test]
    async fn unavailable_arf_source_keeps_dmarc_and_tls_reports() {
        let (stalwart, _calls, _task) = fixture(vec![
            json!({"position": 0, "total": 1, "ids": ["b"]}),
            json!({"list": [{"id": "b", "receivedAt": "2026-01-01T00:00:00Z", "expiresAt": "2026-01-31T00:00:00Z"}]}),
            json!({"list": [{"id": "b", "report": dmarc_report()["report"].clone()}]}),
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"@error": {"type": "forbidden"}}),
        ])
        .await;
        let list = load_reports(&stalwart, MailReportSource::All)
            .await
            .unwrap();
        assert_eq!(list.total, None);
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].kind, MailReportKind::Dmarc);
        assert_eq!(list.sources.len(), 5);
        let arf = list
            .sources
            .iter()
            .find(|source| source.kind == MailReportKind::Arf)
            .unwrap();
        assert_eq!(arf.state, MailReportSourceState::Unavailable);
        assert_eq!(arf.total, None);
        assert_eq!(arf.returned, 0);
        assert!(!arf.bounded);
    }

    #[tokio::test]
    async fn unavailable_arf_is_not_a_genuine_empty_source() {
        let (stalwart, _calls, _task) =
            fixture(vec![json!({"@error": {"type": "forbidden"}})]).await;
        let error = load_reports(&stalwart, MailReportSource::Arf)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "stalwart.unavailable");

        let (stalwart, _calls, _task) =
            fixture(vec![json!({"position": 0, "total": 0, "ids": []})]).await;
        let list = load_reports(&stalwart, MailReportSource::Arf)
            .await
            .unwrap();
        assert_eq!(list.total, Some(0));
        assert!(list.items.is_empty());
        assert_eq!(list.sources.len(), 1);
        assert_eq!(list.sources[0].state, MailReportSourceState::Empty);
        assert_eq!(list.sources[0].total, Some(0));
    }

    #[tokio::test]
    async fn bounded_arf_inventory_reports_partial_coverage() {
        let ids = ('b'..='z').map(|id| id.to_string()).collect::<Vec<_>>();
        let rows = ids
            .iter()
            .map(|id| {
                json!({
                    "id": id,
                    "receivedAt": "2026-01-01T00:00:00Z",
                    "expiresAt": "2026-01-31T00:00:00Z",
                })
            })
            .collect::<Vec<_>>();
        let (stalwart, _calls, _task) = fixture(vec![
            json!({"position": 0, "total": 30, "ids": ids}),
            json!({"list": rows}),
        ])
        .await;
        let list = load_reports(&stalwart, MailReportSource::Arf)
            .await
            .unwrap();
        assert_eq!(list.total, Some(30));
        assert_eq!(list.items.len(), REPORT_LIMIT);
        assert_eq!(list.sources.len(), 1);
        assert_eq!(list.sources[0].state, MailReportSourceState::Ready);
        assert_eq!(list.sources[0].total, Some(30));
        assert_eq!(
            list.sources[0].returned,
            u64::try_from(REPORT_LIMIT).unwrap()
        );
        assert!(list.sources[0].bounded);
    }

    #[tokio::test]
    async fn dmarc_selection_does_not_query_other_report_sources() {
        let (stalwart, calls, _task) = fixture(vec![
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"position": 0, "total": 0, "ids": []}),
        ])
        .await;
        let list = load_reports(&stalwart, MailReportSource::Dmarc)
            .await
            .unwrap();
        assert_eq!(list.sources.len(), 2);
        assert!(
            list.sources
                .iter()
                .all(|source| source.kind == MailReportKind::Dmarc)
        );
        assert_eq!(
            calls.lock().await.as_slice(),
            ["x:DmarcExternalReport/query", "x:DmarcInternalReport/query"]
        );
    }

    fn tls_row() -> MailReportView {
        MailReportView::from_metadata(
            REPORT_SPECS[1],
            &json!({
                "id": "b",
                "receivedAt": "2026-01-01T00:00:00Z",
                "expiresAt": "2026-01-31T00:00:00Z"
            }),
        )
        .unwrap()
    }

    #[test]
    fn tls_report_counters_keep_observed_zero_and_mark_unknown_totals() {
        let mut row = tls_row();
        summary_into(
            MailReportKind::Tls,
            &json!({
                "organizationName": "Example TLS",
                "reportId": "tls-1",
                "dateRangeStart": "2025-12-31T00:00:00Z",
                "dateRangeEnd": "2026-01-01T00:00:00Z",
                "policies": [
                    {"policyDomain": "example.com", "totalSuccessfulSessions": 0, "totalFailedSessions": 0},
                    {"policyDomain": "example.org", "totalSuccessfulSessions": 2, "totalFailedSessions": 1}
                ]
            }),
            &mut row,
        );
        assert!(row.summary_available);
        assert_eq!(row.policy_count, Some(2));
        assert_eq!(row.successful_sessions, Some(2));
        assert_eq!(row.failed_sessions, Some(1));

        let mut row = tls_row();
        summary_into(
            MailReportKind::Tls,
            &json!({"policies": [
                {"policyDomain": "example.com", "totalSuccessfulSessions": 0, "totalFailedSessions": 0}
            ]}),
            &mut row,
        );
        assert!(row.summary_available);
        assert_eq!(row.successful_sessions, Some(0));
        assert_eq!(row.failed_sessions, Some(0));
        let json = serde_json::to_value(&row).unwrap();
        assert_eq!(json["successful_sessions"], 0);
        assert_eq!(json["failed_sessions"], 0);

        let mut row = tls_row();
        summary_into(
            MailReportKind::Tls,
            &json!({"policies": [
                {"policyDomain": "example.com", "totalSuccessfulSessions": 0, "totalFailedSessions": 0},
                {"policyDomain": "example.org", "totalFailedSessions": 2},
                {"policyDomain": "example.net", "totalSuccessfulSessions": "5", "totalFailedSessions": 3}
            ]}),
            &mut row,
        );
        assert!(row.summary_available);
        assert_eq!(row.policy_count, Some(3));
        assert_eq!(row.successful_sessions, None);
        assert_eq!(row.failed_sessions, Some(5));
        let json = serde_json::to_value(&row).unwrap();
        assert!(json["successful_sessions"].is_null());
        assert_eq!(json["failed_sessions"], 5);

        let mut row = tls_row();
        summary_into(MailReportKind::Tls, &json!({"policies": []}), &mut row);
        assert!(row.summary_available);
        assert_eq!(row.policy_count, Some(0));
        assert_eq!(row.successful_sessions, None);
        assert_eq!(row.failed_sessions, None);

        let mut row = tls_row();
        summary_into(MailReportKind::Tls, &json!({}), &mut row);
        assert!(!row.summary_available);
        assert_eq!(row.successful_sessions, None);
        assert_eq!(row.failed_sessions, None);
        assert_eq!(row.policy_count, None);
    }

    #[test]
    fn empty_dmarc_body_is_not_reported_as_a_read_summary() {
        let mut row = MailReportView::from_metadata(REPORT_SPECS[0], &dmarc_report()).unwrap();
        summary_into(MailReportKind::Dmarc, &json!({}), &mut row);
        assert!(!row.summary_available);
        assert_eq!(row.record_count, None);
        assert_eq!(row.domain, None);
    }

    #[test]
    fn private_native_values_never_enter_public_projections() {
        let task = TaskView::from_native(&task()).unwrap();
        let index = IndexQueueView::from_native(&index()).unwrap();
        let native = dmarc_report();
        let mut report = MailReportView::from_metadata(REPORT_SPECS[0], &native).unwrap();
        summary_into(MailReportKind::Dmarc, &native["report"], &mut report);
        let arf = MailReportView::from_metadata(REPORT_SPECS[4], &arf_report()).unwrap();
        let public = serde_json::to_string(&(task, index, report, arf)).unwrap();
        for forbidden in [
            "sender@example.net",
            "192.0.2.77",
            "SMTP relay rejected",
            "user@example.org",
            "198.51.100.7",
            "index worker failed",
            "reports@example.net",
            "abuse@example.net",
            "192.0.2.10",
            "sender@example.com",
            "Report domain",
            "192.0.2.20",
            "arf@example.net",
            "arf@example.com",
            "Feedback report",
            "dmarc=fail",
        ] {
            assert!(
                !public.contains(forbidden),
                "{forbidden} leaked into {public}"
            );
        }
    }

    #[tokio::test]
    async fn report_metadata_survives_an_unreadable_body() {
        let (stalwart, _calls, _task) = fixture(vec![
            json!({"position": 0, "total": 1, "ids": ["b"]}),
            json!({"list": [{"id": "b", "receivedAt": "2026-01-01T00:00:00Z", "expiresAt": "2026-01-31T00:00:00Z"}]}),
            json!({"type": "serverFail"}),
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"position": 0, "total": 0, "ids": []}),
            json!({"position": 0, "total": 0, "ids": []}),
        ])
        .await;
        let list = load_reports(&stalwart, MailReportSource::All)
            .await
            .unwrap();
        assert_eq!(list.items.len(), 1);
        assert!(!list.items[0].summary_available);
        assert_eq!(
            list.items[0].stored_at.unwrap().to_rfc3339(),
            "2026-01-01T00:00:00+00:00"
        );
    }

    #[test]
    fn malformed_native_rows_fail_closed() {
        let mut value = task();
        value["id"] = json!("not a native id");
        assert!(TaskView::from_native(&value).is_err());

        let mut value = index();
        value["queuedUpdates"] = json!(-1);
        assert!(IndexQueueView::from_native(&value).is_err());

        let mut value = dmarc_report();
        value["receivedAt"] = json!("yesterday");
        assert!(MailReportView::from_metadata(REPORT_SPECS[0], &value).is_err());
    }
}
