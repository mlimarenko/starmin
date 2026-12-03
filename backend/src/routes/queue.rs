//! Delivery queue: list, details with per-recipient status, retry and delete.
//!
//! The queue is live operational state, so it is read straight from Stalwart on every request
//! and never cached: a queued message usually changes between two page loads. `filter.text`
//! matches whole words only, so the full queue is read and searched by substring in memory.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use utoipa::{OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, Operator};
use crate::directory;
use crate::error::{AppError, AppResult};
use crate::page::Page;
use crate::table_query::{
    FacetQuery, SortDirection, SortValue, TableFacetOption, TableFacetPage, TableParams, TableSpec,
    array_cell, array_sort_value, facet, facet_page, matches as table_matches, needle,
    parse_filters, parse_sort, search_options, sort_rows,
};

/// Properties the panel reads; enough for the summary and the per-recipient detail.
const QUEUE_PROPERTIES: &[&str] = &[
    "createdAt",
    "nextRetry",
    "returnPath",
    "size",
    "receivedFromIp",
    "recipients",
];

/// Visible, filterable, sortable and facetable columns of the delivery-queue table.
const COLUMNS: &[&str] = &["sender", "recipients", "created_at", "size", "status"];

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/queue", get(list))
        .route("/queue/facets", get(queue_facets))
        .route("/queue/{id}", get(details).delete(delete))
        .route("/queue/{id}/retry", post(retry))
}

#[derive(OpenApi)]
#[openapi(
    paths(list, queue_facets, details, retry, delete),
    components(schemas(
        Page<QueuedSummary>,
        TableFacetPage,
        TableFacetOption,
    ))
)]
pub(crate) struct Api;

/// Overall delivery state derived from the recipients' statuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QueueStatus {
    /// Every recipient is still waiting.
    Scheduled,
    /// Temporary failures; Stalwart will retry them.
    TemporaryFailure,
    /// Permanent failures; Stalwart will not retry them.
    PermanentFailure,
    /// Recipients disagree, or a status this panel does not know.
    Mixed,
    /// Every recipient has been delivered.
    Completed,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct QueuedSummary {
    pub(crate) id: String,
    pub(crate) sender: String,
    /// Envelope recipients, lower-cased and sorted.
    pub(crate) recipients: Vec<String>,
    pub(crate) created_at: Option<DateTime<Utc>>,
    /// When the next delivery attempt is scheduled for the message.
    pub(crate) next_retry: Option<DateTime<Utc>>,
    pub(crate) size: u64,
    pub(crate) status: QueueStatus,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct QueuedDetail {
    #[serde(flatten)]
    pub(crate) summary: QueuedSummary,
    pub(crate) received_from_ip: Option<String>,
    pub(crate) recipients_detail: Vec<QueuedRecipient>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct QueuedRecipient {
    pub(crate) address: String,
    pub(crate) status: String,
    pub(crate) retry_count: u32,
    /// When this recipient's next delivery attempt is due.
    pub(crate) next_retry: Option<DateTime<Utc>>,
    pub(crate) expires_at: Option<DateTime<Utc>>,
    pub(crate) response_code: Option<u16>,
    /// `errorMessage` of a failure, otherwise `responseMessage` of the server.
    pub(crate) message: Option<String>,
}

#[utoipa::path(get, path = "/api/v1/queue", tag = "queue", operation_id = "queue_list", params(TableParams),
    responses((status = 200, body = Page<QueuedSummary>)))]
pub(crate) async fn list(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<TableParams>,
) -> AppResult<Json<Page<QueuedSummary>>> {
    op.require(Capability::ViewQueue)?;
    let filters = parse_filters(params.filters.as_deref(), COLUMNS)?;
    let q_needle = needle(params.q.as_deref())?;
    let (column, direction) =
        parse_sort(&QueueSpec, params.sort_by.as_deref(), params.sort_direction)?;
    // Load the whole authorized set once, then apply the shared search and filters here.
    let mut rows: Vec<QueueRow> = load(&state)
        .await?
        .into_iter()
        .filter(|row| table_matches(&QueueSpec, &filters, q_needle.as_deref(), row))
        .collect();
    sort_rows(&QueueSpec, column, direction, &mut rows);
    let page = crate::table_query::TablePage::slice(rows, params.page, params.per_page);
    Ok(Json(Page {
        total: page.total,
        items: page.items.into_iter().map(|r| r.summary).collect(),
    }))
}

/// Distinct values of one queue column with their counts.
#[utoipa::path(get, path = "/api/v1/queue/facets", tag = "queue", params(FacetQuery),
    responses((status = 200, body = TableFacetPage)))]
pub(crate) async fn queue_facets(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<FacetQuery>,
) -> AppResult<Json<TableFacetPage>> {
    op.require(Capability::ViewQueue)?;
    let column = COLUMNS
        .iter()
        .copied()
        .find(|c| *c == params.column)
        .ok_or_else(|| {
            AppError::invalid("table.query", format!("unknown column {:?}", params.column))
        })?;
    let filters = parse_filters(params.filters.as_deref(), COLUMNS)?;
    let q_needle = needle(params.q.as_deref())?;
    let option_needle = needle(params.search.as_deref())?;
    // The facet sees the unfiltered set: `facet` excludes this column's own filter itself.
    let rows = load(&state).await?;
    let options = search_options(
        facet(&QueueSpec, column, q_needle.as_deref(), &filters, &rows),
        option_needle.as_deref(),
    );
    Ok(Json(facet_page(options, params.page, params.per_page)))
}

/// One queued message as a table row; keeps the raw pieces the typed sort needs.
struct QueueRow {
    summary: QueuedSummary,
    created_at: Option<DateTime<Utc>>,
    status: QueueStatus,
}

/// Zero-sized [`TableSpec`] for the delivery-queue table.
struct QueueSpec;

impl TableSpec for QueueSpec {
    type Row = QueueRow;

    fn columns(&self) -> &'static [&'static str] {
        COLUMNS
    }

    fn value(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        Some(match column {
            "sender" => row.summary.sender.clone(),
            // The joined text is the display/search rendering of the recipient cell.
            "recipients" => row.summary.recipients.join(", "),
            "created_at" => row
                .summary
                .created_at
                .map_or(String::new(), canonical_datetime),
            "size" => row.summary.size.to_string(),
            "status" => status_column(row.status),
            _ => return None,
        })
    }

    /// Recipients filter and facet one address at a time; an empty list is the absent value.
    fn values(&self, row: &Self::Row, column: &'static str) -> Vec<String> {
        if column == "recipients" {
            return array_cell(&row.summary.recipients);
        }
        vec![self.value(row, column).unwrap_or_default()]
    }

    fn search_text(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        // `q` sees every recipient address individually, not only the joined list.
        if column == "recipients" {
            return Some(row.summary.recipients.join(" ").to_lowercase());
        }
        self.value(row, column)
            .map(|value| crate::table_query::fold(&value))
    }

    fn sort_value(&self, row: &Self::Row, column: &'static str) -> SortValue {
        match column {
            "created_at" => row
                .created_at
                .map_or(SortValue::Absent, |at| SortValue::Date(at.to_rfc3339())),
            "size" => SortValue::Number(row.summary.size),
            // The deterministic minimum address, so ties never depend on map order.
            "recipients" => array_sort_value(&row.summary.recipients),
            _ => SortValue::Text(self.value(row, column).unwrap_or_default()),
        }
    }

    fn key(&self, row: &Self::Row) -> String {
        row.summary.id.clone()
    }

    fn default_sort(&self) -> &'static str {
        "created_at"
    }

    fn default_direction(&self) -> SortDirection {
        SortDirection::Desc
    }
}

/// Canonical UTC RFC 3339 rendering used for dates in values, sorting and facets.
fn canonical_datetime(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

fn status_column(status: QueueStatus) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn queue_row(v: &Value) -> QueueRow {
    QueueRow {
        summary: summary(v),
        created_at: datetime(&v["createdAt"]),
        status: summary_status(&v["recipients"]),
    }
}

/// Read every queued message; the shared search, filter and facet routines each apply their rules.
async fn load(state: &AdminState) -> AppResult<Vec<QueueRow>> {
    Ok(
        directory::load_all(&state.stalwart, "QueuedMessage", QUEUE_PROPERTIES)
            .await?
            .iter()
            .map(queue_row)
            .collect(),
    )
}

#[utoipa::path(get, path = "/api/v1/queue/{id}", tag = "queue", operation_id = "queue_details", params(("id" = String, Path)),
    responses((status = 200, body = QueuedDetail), (status = 404)))]
pub(crate) async fn details(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<QueuedDetail>> {
    op.require(Capability::ViewQueue)?;
    Ok(Json(detail(&fetch(&state, &id).await?)))
}

#[utoipa::path(post, path = "/api/v1/queue/{id}/retry", tag = "queue", params(("id" = String, Path)),
    responses((status = 200, body = QueuedDetail), (status = 404), (status = 409)))]
pub(crate) async fn retry(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<QueuedDetail>> {
    op.require(Capability::ManageQueue)?;
    let current = fetch(&state, &id).await?;
    let details = audit_details(&current);
    audit::run(&state.db, &op, "queue.retry", &id, details, async {
        // `nextRetry` is writable (unlike `nextNotify`): setting it to now reschedules delivery.
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        state
            .stalwart
            .manage_set(
                "QueuedMessage",
                json!({ "update": { &id: { "nextRetry": now } } }),
            )
            .await
            .map_err(queue_rejection)?;
        Ok(Json(detail(&fetch(&state, &id).await?)))
    })
    .await
}

/// JMAP `PatchObject` key that targets exactly one recipient map entry: `recipients/<address>`.
/// The address is escaped for the parser Stalwart links: `~` → `~0`, `/` → `~1`, and a literal
/// backslash as `\\`, because that parser consumes `\` as an escape for the next byte. Stalwart
/// parses a non-property key as a JSON Pointer and touches only that entry of the patched map.
pub(crate) fn recipient_pointer(address: &str) -> String {
    let mut pointer = String::with_capacity(address.len() + "recipients/".len());
    pointer.push_str("recipients/");
    for ch in address.chars() {
        match ch {
            '~' => pointer.push_str("~0"),
            '/' => pointer.push_str("~1"),
            '\\' => pointer.push_str("\\\\"),
            _ => pointer.push(ch),
        }
    }
    pointer
}

#[utoipa::path(delete, path = "/api/v1/queue/{id}", tag = "queue", operation_id = "queue_delete", params(("id" = String, Path)),
    responses((status = 204), (status = 404)))]
pub(crate) async fn delete(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    op.require(Capability::ManageQueue)?;
    let current = fetch(&state, &id).await?;
    let details = audit_details(&current);
    audit::run(&state.db, &op, "queue.delete", &id, details, async {
        state
            .stalwart
            .manage_set("QueuedMessage", json!({ "destroy": [&id] }))
            .await?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

/// Read one queued message with the properties the panel uses.
async fn fetch(state: &AdminState, id: &str) -> AppResult<Value> {
    let got = state
        .stalwart
        .manage(
            "x:QueuedMessage/get",
            json!({ "ids": [id], "properties": QUEUE_PROPERTIES }),
        )
        .await?;
    got["list"]
        .get(0)
        .cloned()
        .ok_or(AppError::NotFound("queued message"))
}

/// Translate only the safe allowlisted rejection relevant to this queue action.
fn queue_rejection(error: AppError) -> AppError {
    if let AppError::NativeInvalidProperties(properties) = &error
        && properties.contains(&crate::error::NativeProperty::NextRetry)
    {
        return AppError::conflict(
            "queue.retry_unsupported",
            "this Stalwart version does not allow rescheduling a queued message",
        );
    }
    error
}

fn summary(v: &Value) -> QueuedSummary {
    QueuedSummary {
        id: v["id"].as_str().unwrap_or_default().to_owned(),
        sender: v["returnPath"].as_str().unwrap_or_default().to_owned(),
        recipients: recipient_addresses(v),
        created_at: datetime(&v["createdAt"]),
        next_retry: datetime(&v["nextRetry"]),
        size: v["size"].as_u64().unwrap_or(0),
        status: summary_status(&v["recipients"]),
    }
}

fn detail(v: &Value) -> QueuedDetail {
    let mut recipients_detail: Vec<QueuedRecipient> = v["recipients"]
        .as_object()
        .map(|m| m.iter().map(|(a, r)| recipient(a, r)).collect())
        .unwrap_or_default();
    recipients_detail.sort_by(|a, b| a.address.cmp(&b.address));
    QueuedDetail {
        summary: summary(v),
        received_from_ip: v["receivedFromIp"].as_str().map(str::to_owned),
        recipients_detail,
    }
}

fn recipient(address: &str, r: &Value) -> QueuedRecipient {
    let status = &r["status"];
    QueuedRecipient {
        address: address.to_lowercase(),
        status: status_label(status),
        retry_count: u32::try_from(r["retryCount"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX),
        next_retry: datetime(&r["retryDue"]),
        expires_at: datetime(&r["expires"]["expiresAt"]),
        response_code: status["responseCode"]
            .as_u64()
            .and_then(|c| u16::try_from(c).ok()),
        message: status["errorMessage"]
            .as_str()
            .or_else(|| status["responseMessage"].as_str())
            .map(str::to_owned),
    }
}

/// Envelope recipients of a message, lower-cased and sorted.
fn recipient_addresses(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = v["recipients"]
        .as_object()
        .map(|m| m.keys().map(|a| a.to_lowercase()).collect())
        .unwrap_or_default();
    out.sort();
    out
}

/// Lower-case label of a recipient status; unknown variants keep Stalwart's `@type` verbatim.
fn status_label(status: &Value) -> String {
    match status["@type"].as_str() {
        Some("Scheduled") => "scheduled".to_owned(),
        Some("Completed") => "completed".to_owned(),
        Some("TemporaryFailure") => "temporary_failure".to_owned(),
        Some("PermanentFailure") => "permanent_failure".to_owned(),
        Some(other) => other.to_owned(),
        None => "unknown".to_owned(),
    }
}

fn parse_status(status: &Value) -> Option<QueueStatus> {
    match status["@type"].as_str()? {
        "Scheduled" => Some(QueueStatus::Scheduled),
        "Completed" => Some(QueueStatus::Completed),
        "TemporaryFailure" => Some(QueueStatus::TemporaryFailure),
        "PermanentFailure" => Some(QueueStatus::PermanentFailure),
        _ => None,
    }
}

/// Summary status: the shared recipient status, or `mixed` when they disagree (or are unknown).
fn summary_status(recipients: &Value) -> QueueStatus {
    let Some(map) = recipients.as_object() else {
        return QueueStatus::Scheduled;
    };
    if map.is_empty() {
        return QueueStatus::Scheduled;
    }
    let mut seen: Option<QueueStatus> = None;
    for r in map.values() {
        match parse_status(&r["status"]) {
            Some(status) if seen.is_none() => seen = Some(status),
            Some(status) if seen == Some(status) => {}
            // A differing or unknown status cannot be summarised as one state.
            _ => return QueueStatus::Mixed,
        }
    }
    seen.unwrap_or(QueueStatus::Mixed)
}

fn datetime(v: &Value) -> Option<DateTime<Utc>> {
    v.as_str().and_then(|s| s.parse().ok())
}

fn audit_details(v: &Value) -> Value {
    json!({
        "sender": v["returnPath"].as_str(),
        "recipients": recipient_addresses(v),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(recipients: &Value) -> Value {
        json!({
            "id": "q1",
            "returnPath": "Sender@Example.COM",
            "createdAt": "2024-05-01T10:00:00Z",
            "nextRetry": "2024-05-01T11:00:00Z",
            "size": 1234,
            "receivedFromIp": "192.0.2.10",
            "recipients": recipients,
        })
    }

    #[test]
    fn recipient_status_labels() {
        assert_eq!(status_label(&json!({ "@type": "Scheduled" })), "scheduled");
        assert_eq!(status_label(&json!({ "@type": "Completed" })), "completed");
        assert_eq!(
            status_label(&json!({ "@type": "TemporaryFailure" })),
            "temporary_failure"
        );
        assert_eq!(
            status_label(&json!({ "@type": "PermanentFailure" })),
            "permanent_failure"
        );
        assert_eq!(status_label(&json!({ "@type": "Deferred" })), "Deferred");
        assert_eq!(status_label(&json!({})), "unknown");
    }

    #[test]
    fn summary_status_all_recipients_agree() {
        for (variant, want) in [
            ("Scheduled", QueueStatus::Scheduled),
            ("Completed", QueueStatus::Completed),
            ("TemporaryFailure", QueueStatus::TemporaryFailure),
            ("PermanentFailure", QueueStatus::PermanentFailure),
        ] {
            let rec = json!({ "user@example.org": { "status": { "@type": variant } } });
            assert_eq!(summary_status(&rec), want, "{variant}");
        }
    }

    #[test]
    fn summary_status_mixed_empty_and_unknown() {
        let mixed = json!({
            "a@example.org": { "status": { "@type": "Scheduled" } },
            "b@example.org": { "status": { "@type": "TemporaryFailure" } },
        });
        assert_eq!(summary_status(&mixed), QueueStatus::Mixed);
        let unknown = json!({ "a@example.org": { "status": { "@type": "Deferred" } } });
        assert_eq!(summary_status(&unknown), QueueStatus::Mixed);
        assert_eq!(summary_status(&json!({})), QueueStatus::Scheduled);
        assert_eq!(summary_status(&json!(null)), QueueStatus::Scheduled);
    }

    #[test]
    fn summary_builds_from_message() {
        let v = message(&json!({
            "B@example.org": { "status": { "@type": "Scheduled" } },
            "a@example.org": { "status": { "@type": "Scheduled" } },
        }));
        let s = summary(&v);
        assert_eq!(s.id, "q1");
        assert_eq!(s.sender, "Sender@Example.COM");
        assert_eq!(s.recipients, vec!["a@example.org", "b@example.org"]);
        assert_eq!(s.size, 1234);
        assert_eq!(s.status, QueueStatus::Scheduled);
        assert_eq!(
            s.created_at,
            Some("2024-05-01T10:00:00Z".parse::<DateTime<Utc>>().unwrap())
        );
        assert_eq!(
            s.next_retry,
            Some("2024-05-01T11:00:00Z".parse::<DateTime<Utc>>().unwrap())
        );
    }

    #[test]
    fn detail_maps_recipient_status_payload() {
        let v = message(&json!({
            "user@example.org": {
                "retryCount": 3,
                "retryDue": "2024-05-01T11:30:00Z",
                "expires": { "@type": "Ttl", "expiresAt": "2024-05-02T00:00:00Z" },
                "status": {
                    "@type": "TemporaryFailure",
                    "responseCode": 451,
                    "errorMessage": "connection timed out",
                },
            },
            "done@example.org": {
                "retryCount": 1,
                "status": { "@type": "Completed", "responseCode": 250, "responseMessage": "ok" },
            },
        }));
        let d = detail(&v);
        assert_eq!(d.received_from_ip.as_deref(), Some("192.0.2.10"));
        assert_eq!(d.recipients_detail.len(), 2);
        let failed = &d.recipients_detail[1];
        assert_eq!(failed.address, "user@example.org");
        assert_eq!(failed.status, "temporary_failure");
        assert_eq!(failed.retry_count, 3);
        assert_eq!(failed.response_code, Some(451));
        assert_eq!(failed.message.as_deref(), Some("connection timed out"));
        assert_eq!(
            failed.expires_at,
            Some("2024-05-02T00:00:00Z".parse::<DateTime<Utc>>().unwrap())
        );
        let delivered = &d.recipients_detail[0];
        assert_eq!(delivered.status, "completed");
        assert_eq!(delivered.message.as_deref(), Some("ok"));
    }

    #[test]
    fn search_matches_sender_or_any_recipient_and_size_is_not_searched_by_default() {
        let row = queue_row(&message(&json!({
            "Rcpt@Example.org": { "status": { "@type": "Scheduled" } },
        })));
        let empty = parse_filters(None, COLUMNS).unwrap();
        assert!(table_matches(
            &QueueSpec,
            &empty,
            Some("sender@example.com"),
            &row
        ));
        assert!(table_matches(&QueueSpec, &empty, Some("rcpt@"), &row));
        assert!(!table_matches(
            &QueueSpec,
            &empty,
            Some("nobody@example.org"),
            &row
        ));
        // `size` is a visible column, so the global needle sees its decimal text too.
        assert!(table_matches(&QueueSpec, &empty, Some("1234"), &row));
    }

    #[test]
    fn a_recipient_filter_matches_one_address_and_ors_within_the_column() {
        let row = queue_row(&message(&json!({
            "B@example.org": { "status": { "@type": "Scheduled" } },
            "a@example.org": { "status": { "@type": "Scheduled" } },
        })));
        let one = parse_filters(Some(r#"{"recipients":["b@example.org"]}"#), COLUMNS).unwrap();
        assert!(table_matches(&QueueSpec, &one, None, &row));
        let either = parse_filters(
            Some(r#"{"recipients":["nobody@example.org","a@example.org"]}"#),
            COLUMNS,
        )
        .unwrap();
        assert!(
            table_matches(&QueueSpec, &either, None, &row),
            "OR within the column"
        );
        let none = parse_filters(Some(r#"{"recipients":["z@example.org"]}"#), COLUMNS).unwrap();
        assert!(!table_matches(&QueueSpec, &none, None, &row));
    }

    /// The confirmed multi-value class: recipients facet one address each, an overlap is not a
    /// substring, a repeated address counts once, and an empty recipient list is selectable.
    #[test]
    fn recipients_facet_individual_addresses_without_substring_or_duplicate_matches() {
        let rows = vec![
            queue_row(&message(&json!({
                "a@example.org": { "status": { "@type": "Scheduled" } },
                "b@example.org": { "status": { "@type": "Scheduled" } },
            }))),
            queue_row(&message(&json!({
                "ann@example.org": { "status": { "@type": "Scheduled" } },
            }))),
            queue_test_row("dup", &["dup@example.org", "dup@example.org"]),
            queue_test_row("none", &[]),
        ];
        let options = facet(
            &QueueSpec,
            "recipients",
            None,
            &parse_filters(None, COLUMNS).unwrap(),
            &rows,
        );
        let counts: std::collections::BTreeMap<String, u64> =
            options.into_iter().map(|o| (o.value, o.count)).collect();
        assert_eq!(counts.get("a@example.org"), Some(&1));
        assert_eq!(counts.get("ann@example.org"), Some(&1));
        assert_eq!(counts.get("dup@example.org"), Some(&1), "dedup per row");
        assert_eq!(counts.get(""), Some(&1), "empty recipient cell offered");
        assert!(
            !counts.contains_key("a@example.org, b@example.org"),
            "no joined option"
        );

        let one = parse_filters(Some(r#"{"recipients":["a@example.org"]}"#), COLUMNS).unwrap();
        assert!(table_matches(&QueueSpec, &one, None, &rows[0]));
        assert!(
            !table_matches(&QueueSpec, &one, None, &rows[1]),
            "no substring"
        );

        let empty = parse_filters(Some(r#"{"recipients":[""]}"#), COLUMNS).unwrap();
        assert!(table_matches(&QueueSpec, &empty, None, &rows[3]));
        assert!(!table_matches(&QueueSpec, &empty, None, &rows[0]));
    }

    /// A queue row with explicit recipients, for array-cell tests.
    fn queue_test_row(id: &str, recipients: &[&str]) -> QueueRow {
        QueueRow {
            summary: QueuedSummary {
                id: id.into(),
                sender: "sender@example.com".into(),
                recipients: recipients.iter().map(|a| (*a).to_owned()).collect(),
                created_at: None,
                next_retry: None,
                size: 0,
                status: QueueStatus::Scheduled,
            },
            created_at: None,
            status: QueueStatus::Scheduled,
        }
    }

    #[test]
    fn numeric_size_sorts_numerically_and_dates_nulls_sink_in_both_directions() {
        let mut rows = vec![
            queue_row(&message_with_size("q1", 2, Some("2024-05-01T10:00:00Z"))),
            queue_row(&message_with_size("q2", 10, Some("2024-05-02T10:00:00Z"))),
            queue_row(&message_with_size("q3", 10, None)),
        ];
        sort_rows(&QueueSpec, "size", SortDirection::Asc, &mut rows);
        assert_eq!(
            rows.iter().map(|r| r.summary.size).collect::<Vec<_>>(),
            vec![2, 10, 10],
            "2 before 10"
        );
        sort_rows(&QueueSpec, "created_at", SortDirection::Asc, &mut rows);
        assert_eq!(rows.last().unwrap().summary.id, "q3", "absent date last");
        sort_rows(&QueueSpec, "created_at", SortDirection::Desc, &mut rows);
        assert_eq!(
            rows.last().unwrap().summary.id,
            "q3",
            "absent date still last"
        );
        assert_eq!(rows.first().unwrap().summary.id, "q2");
    }

    #[test]
    fn equal_sizes_tie_break_on_the_stable_id() {
        let mut rows = vec![
            queue_row(&message_with_size("q2", 10, Some("2024-05-01T10:00:00Z"))),
            queue_row(&message_with_size("q1", 10, Some("2024-05-01T10:00:00Z"))),
        ];
        sort_rows(&QueueSpec, "size", SortDirection::Asc, &mut rows);
        assert_eq!(
            rows.iter()
                .map(|r| r.summary.id.as_str())
                .collect::<Vec<_>>(),
            vec!["q1", "q2"]
        );
    }

    #[test]
    fn queue_facet_excludes_its_own_column_filter_and_counts_outside_the_page() {
        let rows = vec![
            queue_row(&message_with_size("q1", 100, Some("2024-05-01T10:00:00Z"))),
            queue_row(&message_with_size("q2", 100, Some("2024-05-02T10:00:00Z"))),
            queue_row(&message_with_size("q3", 200, Some("2024-05-03T10:00:00Z"))),
        ];
        // A filter on `size=100` still counts the `200` option: the facet ignores its own column.
        let filters = parse_filters(Some(r#"{"size":["100"]}"#), COLUMNS).unwrap();
        let options = facet(&QueueSpec, "size", None, &filters, &rows);
        let counts: std::collections::BTreeMap<String, u64> =
            options.into_iter().map(|o| (o.value, o.count)).collect();
        assert_eq!(counts.get("100"), Some(&2));
        assert_eq!(counts.get("200"), Some(&1));
    }

    #[test]
    fn queue_facet_option_search_narrows_and_total_counts_every_option() {
        let rows = vec![
            queue_row(&message_with_size("q1", 100, Some("2024-05-01T10:00:00Z"))),
            queue_row(&message_with_size("q2", 200, Some("2024-05-02T10:00:00Z"))),
        ];
        let options = search_options(
            facet(
                &QueueSpec,
                "size",
                None,
                &parse_filters(None, COLUMNS).unwrap(),
                &rows,
            ),
            Some("10"),
        );
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].value, "100");
        let paged = facet_page(options, 0, 50);
        assert_eq!(paged.total, 1);
    }

    fn message_with_size(id: &str, size: u64, created: Option<&str>) -> Value {
        json!({
            "id": id,
            "returnPath": "sender@example.com",
            "createdAt": created,
            "size": size,
            "recipients": { "r@example.org": { "status": { "@type": "Scheduled" } } },
        })
    }

    /// Regression for the confirmed class: a queued message without a `createdAt` projects its
    /// `created_at` cell as `Some("")`, so the empty facet option must count it and the empty
    /// filter value must select it — while a real timestamp is untouched.
    #[test]
    fn missing_timestamp_projects_an_empty_cell_that_facets_and_filters_on_empty() {
        let rows = vec![
            queue_row(&message_with_size(
                "dated",
                10,
                Some("2024-05-01T10:00:00Z"),
            )),
            queue_row(&message_with_size("undated", 10, None)),
        ];
        let options = facet(
            &QueueSpec,
            "created_at",
            None,
            &parse_filters(None, COLUMNS).unwrap(),
            &rows,
        );
        let empty_count = options
            .iter()
            .find(|o| o.value.is_empty())
            .map_or(0, |o| o.count);
        assert_eq!(
            empty_count, 1,
            "the undated message offers the empty option"
        );

        let empty_only = parse_filters(Some(r#"{"created_at":[""]}"#), COLUMNS).unwrap();
        assert!(
            table_matches(&QueueSpec, &empty_only, None, &rows[1]),
            "empty selects undated"
        );
        assert!(
            !table_matches(&QueueSpec, &empty_only, None, &rows[0]),
            "dated is not empty"
        );

        // An explicitly empty array is a cleared filter, not a match-nothing filter.
        let cleared = parse_filters(Some(r#"{"created_at":[]}"#), COLUMNS).unwrap();
        assert!(table_matches(&QueueSpec, &cleared, None, &rows[0]));
        assert!(table_matches(&QueueSpec, &cleared, None, &rows[1]));
    }

    #[test]
    fn recipient_pointer_escapes_json_pointer_tokens() {
        // Slash and tilde are legal in a local part; both are escaped per RFC 6901.
        assert_eq!(
            recipient_pointer("a/b@example.org"),
            "recipients/a~1b@example.org"
        );
        assert_eq!(
            recipient_pointer("a~b@example.org"),
            "recipients/a~0b@example.org"
        );
        assert_eq!(
            recipient_pointer("a~1/b@example.org"),
            "recipients/a~01~1b@example.org"
        );
        // The linked parser consumes `\` as an escape for the next byte, so a
        // literal backslash is doubled instead of being sent as-is.
        assert_eq!(
            recipient_pointer("a\\b@example.org"),
            "recipients/a\\\\b@example.org"
        );
    }

    /// The real router over a lazy (never connecting) pool: enough to prove route shape and
    /// the authentication boundary without a database.
    fn test_router() -> axum::Router {
        router().with_state(test_state(
            crate::config::test_settings(),
            sqlx::postgres::PgPoolOptions::new()
                .connect_lazy_with(sqlx::postgres::PgConnectOptions::new()),
        ))
    }

    fn test_state(
        settings: crate::config::Settings,
        db: sqlx::PgPool,
    ) -> std::sync::Arc<AdminState> {
        use std::sync::Arc;
        Arc::new(AdminState {
            stalwart: crate::stalwart::Stalwart::new(&settings.stalwart).unwrap(),
            directory: crate::directory::Directory::default(),
            metrics: Arc::new(
                crate::metrics::Metrics::new(
                    &settings.stalwart.metrics,
                    &settings.stalwart,
                    crate::stalwart::Stalwart::new(&settings.stalwart).unwrap(),
                )
                .unwrap(),
            ),
            local_admin: None,
            sso: None,
            login_limiter: crate::auth::local::LoginLimiter::default(),
            db,
            settings,
        })
    }

    async fn rejection_fixture(
        db: sqlx::PgPool,
    ) -> (std::sync::Arc<AdminState>, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let fixture = axum::Router::new().route("/jmap/", axum::routing::post(|Json(request): Json<Value>| async move {
            let call = &request["methodCalls"][0];
            let method = call[0].as_str().unwrap();
            let result = if method.ends_with("/get") {
                json!({"list": [message(&json!({"a@example.org": {"status": {"@type": "Scheduled"}}, "b@example.org": {"status": {"@type": "Scheduled"}}}))]})
            } else {
                let property = if call[1]["update"]["q1"].get("nextRetry").is_some() { "nextRetry" } else { "recipients" };
                json!({"notUpdated": {"q1": {"type": "invalidProperties", "properties": [property, "PRIVATE_NATIVE_SENTINEL"], "description": "PRIVATE_NATIVE_SENTINEL"}}})
            };
            Json(json!({"methodResponses": [[method, result, "0"]]}))
        }));
        let task = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let mut settings = crate::config::test_settings();
        settings.stalwart.base_url = format!("http://{address}").parse().unwrap();
        (test_state(settings, db), task)
    }

    #[tokio::test]
    async fn queue_property_rejections_keep_stable_codes_and_audit_failures() {
        let url = std::env::var("DATABASE_URL").expect("required PostgreSQL");
        let options: sqlx::postgres::PgConnectOptions = url.parse().unwrap();
        let admin = sqlx::PgPool::connect_with(options.clone()).await.unwrap();
        let schema = format!(
            "queue_{}",
            crate::auth::random_token()
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
        )
        .to_lowercase();
        // Schema is generated from a fixed prefix and ASCII alphanumerics.
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&admin)
            .await
            .unwrap();
        let path = schema.clone();
        let db = sqlx::postgres::PgPoolOptions::new()
            .after_connect(move |connection, _| {
                let sql = format!("SET search_path TO {path}");
                Box::pin(async move {
                    // search_path contains only the generated ASCII-alphanumeric schema.
                    sqlx::query(sqlx::AssertSqlSafe(sql))
                        .execute(connection)
                        .await?;
                    Ok(())
                })
            })
            .connect_with(options)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let (state, task) = rejection_fixture(db.clone()).await;
        let operator = || Operator {
            delegation: None,
            user_id: 0,
            login: "example".into(),
            name: "Example".into(),
            role: crate::auth::Role::Admin,
            csrf_token: String::new(),
            ip: None,
        };
        let retry_error = retry(State(state.clone()), operator(), Path("q1".into()))
            .await
            .unwrap_err();
        assert!(!format!("{retry_error:?} {retry_error}").contains("PRIVATE_NATIVE_SENTINEL"));
        let outcomes: Vec<String> = sqlx::query_scalar("SELECT outcome FROM audit_log ORDER BY id")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(outcomes, ["error"]);
        task.abort();
        db.close().await;
        // Schema is generated from a fixed prefix and ASCII alphanumerics.
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(&admin)
            .await
            .unwrap();
        admin.close().await;
        assert_eq!(retry_error.code(), "queue.retry_unsupported");
    }

    #[tokio::test]
    async fn cancel_route_is_not_registered() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use tower::ServiceExt as _;

        let app = test_router();
        let cancel = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/queue/q1/recipients/cancel")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"address":"a@example.org"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cancel.status(), StatusCode::NOT_FOUND);

        // A sibling path that is not routed answers 404, so 401 above proves registration.
        let missing = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/queue/q1/recipients")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }
}
