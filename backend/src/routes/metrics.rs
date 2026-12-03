//! Metrics dashboard: a current overview, bounded history series and drill-down reports.
//!
//! Everything here is derived from the panel's own samples of the Stalwart community
//! Prometheus endpoint plus the native queue count. Raw counters are counts of *events* —
//! delivery attempts and classifications — not unique
//! messages, and every response carries the raw counter names it summed so the UI cannot
//! misrepresent them. When the source is not `ok`, group values are `null` (never a faked
//! zero) and the reason travels in `source_state`.
//!
//! The native exposition also carries server gauges (user/domain counts, memory, active
//! connections) and activity counters (IMAP appends, authentication outcomes, JMAP calls);
//! `server` and `activity` expose exactly those families, read by their emitted names so an
//! absent gauge or counter is `null`, never a fabricated zero.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};

use crate::app::AdminState;
use crate::auth::{Capability, Operator};
use crate::error::{AppError, AppResult};
use crate::metrics::{MetricsSnapshot, SampleRow, SourceState, server_id};

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/metrics/overview", get(overview))
        .route("/metrics/series", get(series))
        .route("/metrics/reports/{kind}", get(reports))
}

#[derive(OpenApi)]
#[openapi(
    paths(overview, series, reports),
    components(schemas(
        Overview,
        MetricGroup,
        ServerMetrics,
        ActivityMetrics,
        Series,
        SeriesPoint,
        Coverage,
        CoverageReason,
        Report,
        ReportCategory,
        Window,
        SourceState
    ))
)]
pub(crate) struct Api;

/// Stalwart event counters use the `stalwart_` prefix, underscored event ids and `_total` suffix.
/// Recipients delivered by outbound delivery.
const DELIVERED_SOURCES: &[&str] = &["stalwart_delivery_delivered_total"];
/// Failed or rejected outbound deliveries.
const FAILED_SOURCES: &[&str] = &[
    "stalwart_delivery_rcpt_to_failed_total",
    "stalwart_delivery_rcpt_to_rejected_total",
    "stalwart_delivery_message_rejected_total",
    "stalwart_delivery_dsn_temp_fail_total",
    "stalwart_delivery_dsn_perm_fail_total",
];
/// Messages ingested as spam. Classification attempts also include ham and must not be added.
const SPAM_SOURCES: &[&str] = &["stalwart_message_ingest_spam_total"];
/// Blocked connections/IPs.
const BLOCKED_SOURCES: &[&str] = &["stalwart_security_ip_blocked_total"];

/// Native activity counters: the panel reads exactly the emitted family names, so a counter
/// the server did not emit is `null`. Each is mapped to its constant by name (never summed
/// with a guessed alias), because Stalwart emits its own names verbatim.
/// Messages appended to a mailbox over IMAP.
const IMAP_APPENDED_SOURCE: &str = "stalwart_message_ingest_imap_append_total";
/// Successful and failed authentication attempts.
const AUTH_SUCCESS_SOURCE: &str = "stalwart_auth_success_total";
const AUTH_FAILED_SOURCE: &str = "stalwart_auth_failed_total";
/// JMAP method invocations.
const JMAP_CALLS_SOURCE: &str = "stalwart_jmap_method_call_total";

/// Native server gauges, mapped to their emitted family names. Connection gauges are the
/// `*_active_connections` family.
const USERS_GAUGE: &str = "stalwart_users";
const DOMAINS_GAUGE: &str = "stalwart_domains";
const MEMORY_BYTES_GAUGE: &str = "stalwart_server_memory_bytes";
const SMTP_CONNECTIONS_GAUGE: &str = "stalwart_smtp_active_connections";
const IMAP_CONNECTIONS_GAUGE: &str = "stalwart_imap_active_connections";
const DELIVERY_CONNECTIONS_GAUGE: &str = "stalwart_delivery_active_connections";
const HTTP_CONNECTIONS_GAUGE: &str = "stalwart_http_active_connections";
const POP3_CONNECTIONS_GAUGE: &str = "stalwart_pop3_active_connections";
const SIEVE_CONNECTIONS_GAUGE: &str = "stalwart_sieve_active_connections";

/// Category tables for the drill-down reports.
const SPAM_CATEGORIES: &[(&str, &[&str])] = &[
    ("ingested_spam", &["stalwart_message_ingest_spam_total"]),
    ("ingested_ham", &["stalwart_message_ingest_ham_total"]),
    ("classifications", &["stalwart_spam_classify_total"]),
    (
        "filter_errors",
        &[
            "stalwart_spam_dnsbl_error_total",
            "stalwart_spam_pyzor_error_total",
        ],
    ),
    (
        "authentication_failures_dkim",
        &[
            "stalwart_smtp_dkim_fail_total",
            "stalwart_smtp_dkim2_fail_total",
        ],
    ),
    (
        "authentication_failures_spf",
        &[
            "stalwart_smtp_spf_from_fail_total",
            "stalwart_smtp_spf_ehlo_fail_total",
        ],
    ),
    (
        "authentication_failures_dmarc",
        &["stalwart_smtp_dmarc_fail_total"],
    ),
    (
        "authentication_failures_reverse_dns",
        &["stalwart_smtp_iprev_fail_total"],
    ),
];
const BLOCKED_CATEGORIES: &[(&str, &[&str])] = &[
    ("ip_blocked", &["stalwart_security_ip_blocked_total"]),
    (
        "authentication_bans",
        &["stalwart_security_authentication_ban_total"],
    ),
    ("abuse_bans", &["stalwart_security_abuse_ban_total"]),
    ("scan_bans", &["stalwart_security_scan_ban_total"]),
    ("loiter_bans", &["stalwart_security_loiter_ban_total"]),
    ("unauthorized", &["stalwart_security_unauthorized_total"]),
];
const ERROR_CATEGORIES: &[(&str, &[&str])] = &[
    ("smtp_errors", &["stalwart_smtp_error_total"]),
    ("ingest_errors", &["stalwart_message_ingest_error_total"]),
    (
        "parse_failures",
        &["stalwart_smtp_message_parse_failed_total"],
    ),
    (
        "delivery_rejected",
        &["stalwart_delivery_message_rejected_total"],
    ),
    (
        "delivery_recipient_failed",
        &["stalwart_delivery_rcpt_to_failed_total"],
    ),
    (
        "delivery_recipient_rejected",
        &["stalwart_delivery_rcpt_to_rejected_total"],
    ),
    (
        "permanent_bounces",
        &[
            "stalwart_delivery_dsn_perm_fail_total",
            "stalwart_delivery_double_bounce_total",
        ],
    ),
    (
        "queue_blob_missing",
        &["stalwart_queue_blob_not_found_total"],
    ),
];
const QUEUE_CATEGORIES: &[(&str, &[&str])] = &[
    ("messages_queued", &["stalwart_queue_message_queued_total"]),
    (
        "authenticated_messages_queued",
        &["stalwart_queue_authenticated_message_queued_total"],
    ),
    ("back_pressure", &["stalwart_queue_back_pressure_total"]),
    (
        "rate_limit_exceeded",
        &["stalwart_queue_rate_limit_exceeded_total"],
    ),
    ("quota_exceeded", &["stalwart_queue_quota_exceeded_total"]),
];

/// A group of raw counters summed into one `value`; `value` is `null` when the source is not ok or
/// none of the group's counters appeared in the exposition (an absent group is unknown, not zero).
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct MetricGroup {
    /// Raw Prometheus counters summed into `value`; counts of events, not unique messages.
    pub(crate) sources: Vec<String>,
    pub(crate) value: Option<f64>,
}

/// Native server gauges read by their emitted family names. Every field is `null` when the
/// source is not `ok` or the gauge was absent from the exposition — an unknown gauge is never a
/// fabricated zero. A gauge that the server genuinely emitted as `0` (no active connection) is
/// kept as `Some(0.0)`.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ServerMetrics {
    pub(crate) users: Option<f64>,
    pub(crate) domains: Option<f64>,
    pub(crate) memory_bytes: Option<f64>,
    pub(crate) smtp_connections: Option<f64>,
    pub(crate) imap_connections: Option<f64>,
    pub(crate) delivery_connections: Option<f64>,
    pub(crate) http_connections: Option<f64>,
    pub(crate) pop3_connections: Option<f64>,
    pub(crate) sieve_connections: Option<f64>,
}

/// Native activity counters, one `MetricGroup` per counter, read by their emitted family names.
/// Each group's `sources` names the single counter summed, and `value` is `null` when the source
/// is not `ok` or the server did not emit that counter; a real zero is preserved.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ActivityMetrics {
    /// Messages appended to a mailbox over IMAP (`stalwart_message_ingest_imap_append_total`).
    pub(crate) imap_appended: MetricGroup,
    /// Successful authentication attempts (`stalwart_auth_success_total`).
    pub(crate) auth_success: MetricGroup,
    /// Failed authentication attempts (`stalwart_auth_failed_total`).
    pub(crate) auth_failed: MetricGroup,
    /// JMAP method invocations (`stalwart_jmap_method_call_total`).
    pub(crate) jmap_calls: MetricGroup,
}

/// Current snapshot summary.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Overview {
    /// When the panel polled the source (never a server-start notion).
    pub(crate) polled_at: DateTime<Utc>,
    pub(crate) source_state: SourceState,
    /// Messages waiting for delivery, from `x:QueuedMessage/query`; `null` when unreachable.
    pub(crate) queue_total: Option<u64>,
    pub(crate) delivered: MetricGroup,
    pub(crate) failed: MetricGroup,
    pub(crate) spam: MetricGroup,
    pub(crate) blocked: MetricGroup,
    /// Native server gauges; every field is unknown (`null`) when the source is not ok.
    pub(crate) server: ServerMetrics,
    /// Native activity counters; each group is unknown (`null`) when absent or the source is not ok.
    pub(crate) activity: ActivityMetrics,
}

/// One stored sample point; counters are cumulative and reset with the server process.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct SeriesPoint {
    pub(crate) polled_at: DateTime<Utc>,
    pub(crate) source_state: SourceState,
    pub(crate) delivered: Option<f64>,
    pub(crate) spam: Option<f64>,
    pub(crate) blocked: Option<f64>,
    /// Cumulative counters, `null` when the sample could not read the source.
    pub(crate) imap_appended: Option<f64>,
    pub(crate) auth_success: Option<f64>,
    pub(crate) auth_failed: Option<f64>,
    pub(crate) jmap_calls: Option<f64>,
    /// Gauges carried by the stored sample, `null` when absent or the source was not ok.
    pub(crate) memory_bytes: Option<f64>,
    /// A counter in this sample decreased since the previous sample (the server restarted).
    pub(crate) reset_detected: bool,
    /// More than two scrape intervals elapsed before this sample.
    pub(crate) gap_detected: bool,
}

/// Why a stored window is not fully trustworthy; `Coverage::reason` is `null` when complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CoverageReason {
    /// The window is not fully stored: samples are missing.
    Partial,
    /// A counter reset was detected inside the window.
    Reset,
    /// A scrape gap was detected inside the window.
    Gap,
    /// A sample inside the window could not read the metrics source.
    Unavailable,
}

/// How much of the requested window the panel actually stored and whether it is usable.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Coverage {
    pub(crate) sample_count: i64,
    pub(crate) expected_samples: i64,
    pub(crate) covered_seconds: i64,
    pub(crate) requested_seconds: i64,
    /// `true` only when the window is fully stored with no reset, gap or unreadable sample.
    pub(crate) complete: bool,
    /// Why the window is not complete; `null` when `complete`.
    pub(crate) reason: Option<CoverageReason>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Series {
    pub(crate) window: String,
    pub(crate) from: DateTime<Utc>,
    pub(crate) to: DateTime<Utc>,
    pub(crate) expected_interval_seconds: i32,
    pub(crate) points: Vec<SeriesPoint>,
    pub(crate) coverage: Coverage,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ReportCategory {
    pub(crate) name: String,
    pub(crate) sources: Vec<String>,
    pub(crate) value: Option<f64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Report {
    pub(crate) kind: String,
    pub(crate) source_state: SourceState,
    /// Present only for the `queue` report: native queued-message total.
    pub(crate) queue_total: Option<u64>,
    pub(crate) categories: Vec<ReportCategory>,
}

/// History window of the series endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
pub(crate) enum Window {
    #[serde(rename = "24h")]
    H24,
    #[serde(rename = "7d")]
    D7,
}

impl Window {
    fn duration(self) -> Duration {
        match self {
            Self::H24 => Duration::hours(24),
            Self::D7 => Duration::days(7),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::H24 => "24h",
            Self::D7 => "7d",
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct SeriesQuery {
    /// History window: `24h` (default) or `7d`.
    pub(crate) window: Option<Window>,
}

/// Drill-down kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReportKind {
    Spam,
    Blocked,
    Errors,
    Queue,
}

impl ReportKind {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "spam" => Some(Self::Spam),
            "blocked" => Some(Self::Blocked),
            "errors" => Some(Self::Errors),
            "queue" => Some(Self::Queue),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Spam => "spam",
            Self::Blocked => "blocked",
            Self::Errors => "errors",
            Self::Queue => "queue",
        }
    }

    fn categories(self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Self::Spam => SPAM_CATEGORIES,
            Self::Blocked => BLOCKED_CATEGORIES,
            Self::Errors => ERROR_CATEGORIES,
            Self::Queue => QUEUE_CATEGORIES,
        }
    }
}

/// Current snapshot: counter groups and the live native queue total.
#[utoipa::path(get, path = "/api/v1/metrics/overview", tag = "metrics",
    responses((status = 200, body = Overview)))]
pub(crate) async fn overview(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<Overview>> {
    op.require(Capability::ViewMetrics)?;
    let snapshot = state.metrics.scrape().await;
    let queue_total = native_queue_total(&state).await;
    Ok(Json(overview_from(&snapshot, queue_total)))
}

/// Bounded history points with honest coverage.
#[utoipa::path(get, path = "/api/v1/metrics/series", tag = "metrics", params(SeriesQuery),
    responses((status = 200, body = Series), (status = 400)))]
pub(crate) async fn series(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(q): Query<SeriesQuery>,
) -> AppResult<Json<Series>> {
    op.require(Capability::ViewMetrics)?;
    let window = q.window.unwrap_or(Window::H24);
    let now = Utc::now();
    let rows = samples_between(&state, now - window.duration(), now).await?;
    Ok(Json(series_from(&rows, window, now)))
}

/// Drill-down report; an unknown kind is a 404, an unreachable source yields null values.
#[utoipa::path(get, path = "/api/v1/metrics/reports/{kind}", tag = "metrics",
    params(("kind" = String, Path)), responses((status = 200, body = Report), (status = 404)))]
pub(crate) async fn reports(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(kind): Path<String>,
) -> AppResult<Json<Report>> {
    op.require(Capability::ViewMetrics)?;
    let kind = ReportKind::parse(&kind).ok_or(AppError::NotFound("metrics report"))?;
    let snapshot = state.metrics.scrape().await;
    let queue_total = native_queue_total(&state).await;
    Ok(Json(report_from(kind, &snapshot, queue_total)))
}

async fn samples_between(
    state: &AdminState,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> AppResult<Vec<SampleRow>> {
    Ok(sqlx::query_as(
        "SELECT polled_at, source_state, source_reason, counters, gauges, \
         expected_interval_seconds, reset_detected, gap_detected FROM metrics_samples \
         WHERE server_id = $1 AND polled_at >= $2 AND polled_at <= $3 ORDER BY polled_at, id",
    )
    .bind(server_id(&state.settings.stalwart.base_url))
    .bind(from)
    .bind(to)
    .fetch_all(&state.db)
    .await?)
}

/// The native queue total from `x:QueuedMessage/query`, or `None` when the query fails. The
/// failure is logged, never silently swallowed: the caller renders "queue count unavailable".
async fn native_queue_total(state: &AdminState) -> Option<u64> {
    match state.metrics.queue_total().await {
        Ok(total) => Some(total),
        Err(e) => {
            tracing::warn!(error = %e, "native queue count could not be read");
            None
        }
    }
}

/// Sum of the raw counters that are present; `None` when none of the group's sources appeared in
/// the exposition, because an absent group is unknown, not a real zero.
fn sum_present(sources: &[&str], counters: &BTreeMap<String, f64>) -> Option<f64> {
    let mut seen = false;
    let mut sum = 0.0;
    for source in sources {
        if let Some(&value) = counters.get(*source) {
            seen = true;
            sum += value;
        }
    }
    seen.then_some(sum)
}

/// One raw sample by its emitted name; an absent name is unknown (`None`), never a zero.
fn value_of(series: &BTreeMap<String, f64>, name: &str) -> Option<f64> {
    series.get(name).copied()
}

fn group(sources: &[&str], counters: &BTreeMap<String, f64>, available: bool) -> MetricGroup {
    MetricGroup {
        sources: sources.iter().map(|s| (*s).to_owned()).collect(),
        value: if available {
            sum_present(sources, counters)
        } else {
            None
        },
    }
}

fn overview_from(snapshot: &MetricsSnapshot, queue_total: Option<u64>) -> Overview {
    let available = snapshot.source_state.is_ok();
    let gauge = |name: &str| {
        if available {
            value_of(&snapshot.gauges, name)
        } else {
            None
        }
    };
    Overview {
        polled_at: snapshot.polled_at,
        source_state: snapshot.source_state.clone(),
        queue_total,
        delivered: group(DELIVERED_SOURCES, &snapshot.counters, available),
        failed: group(FAILED_SOURCES, &snapshot.counters, available),
        spam: group(SPAM_SOURCES, &snapshot.counters, available),
        blocked: group(BLOCKED_SOURCES, &snapshot.counters, available),
        server: ServerMetrics {
            users: gauge(USERS_GAUGE),
            domains: gauge(DOMAINS_GAUGE),
            memory_bytes: gauge(MEMORY_BYTES_GAUGE),
            smtp_connections: gauge(SMTP_CONNECTIONS_GAUGE),
            imap_connections: gauge(IMAP_CONNECTIONS_GAUGE),
            delivery_connections: gauge(DELIVERY_CONNECTIONS_GAUGE),
            http_connections: gauge(HTTP_CONNECTIONS_GAUGE),
            pop3_connections: gauge(POP3_CONNECTIONS_GAUGE),
            sieve_connections: gauge(SIEVE_CONNECTIONS_GAUGE),
        },
        activity: ActivityMetrics {
            imap_appended: group(&[IMAP_APPENDED_SOURCE], &snapshot.counters, available),
            auth_success: group(&[AUTH_SUCCESS_SOURCE], &snapshot.counters, available),
            auth_failed: group(&[AUTH_FAILED_SOURCE], &snapshot.counters, available),
            jmap_calls: group(&[JMAP_CALLS_SOURCE], &snapshot.counters, available),
        },
    }
}

fn series_from(rows: &[SampleRow], window: Window, now: DateTime<Utc>) -> Series {
    let from = now - window.duration();
    let interval = rows.last().map_or(60, |r| r.expected_interval_seconds);
    let points = rows
        .iter()
        .map(|row| {
            let counters = row.counters();
            let gauges = row.gauges();
            let available = row.state().is_ok();
            let value = |sources: &[&str]| {
                if available {
                    sum_present(sources, &counters)
                } else {
                    None
                }
            };
            let counter = |name: &str| {
                if available {
                    value_of(&counters, name)
                } else {
                    None
                }
            };
            SeriesPoint {
                polled_at: row.polled_at,
                source_state: row.state(),
                delivered: value(DELIVERED_SOURCES),
                spam: value(SPAM_SOURCES),
                blocked: value(BLOCKED_SOURCES),
                imap_appended: counter(IMAP_APPENDED_SOURCE),
                auth_success: counter(AUTH_SUCCESS_SOURCE),
                auth_failed: counter(AUTH_FAILED_SOURCE),
                jmap_calls: counter(JMAP_CALLS_SOURCE),
                memory_bytes: if available {
                    value_of(&gauges, MEMORY_BYTES_GAUGE)
                } else {
                    None
                },
                reset_detected: row.reset_detected,
                gap_detected: row.gap_detected,
            }
        })
        .collect();
    let requested_seconds = window.duration().num_seconds();
    let covered_seconds = match (rows.first(), rows.last()) {
        (Some(first), Some(last)) => last
            .polled_at
            .signed_duration_since(first.polled_at.max(from))
            .num_seconds()
            .max(0),
        _ => 0,
    };
    let expected_samples = if interval > 0 {
        requested_seconds / i64::from(interval)
    } else {
        0
    };
    let sample_count = i64::try_from(rows.len()).unwrap_or(i64::MAX);
    let fully_stored = sample_count >= expected_samples
        && rows
            .first()
            .is_some_and(|first| first.polled_at <= from + Duration::seconds(i64::from(interval)));
    // Coverage is only complete when the window is fully stored *and* every sample is usable; the
    // reason names the first condition that breaks it so a full window with a reset is not
    // mislabelled as partial.
    let reason = if rows.iter().any(|row| row.reset_detected) {
        Some(CoverageReason::Reset)
    } else if rows.iter().any(|row| row.gap_detected) {
        Some(CoverageReason::Gap)
    } else if rows.iter().any(|row| !row.state().is_ok()) {
        Some(CoverageReason::Unavailable)
    } else if fully_stored {
        None
    } else {
        Some(CoverageReason::Partial)
    };
    Series {
        window: window.label().to_owned(),
        from,
        to: now,
        expected_interval_seconds: interval,
        points,
        coverage: Coverage {
            sample_count,
            expected_samples,
            covered_seconds,
            requested_seconds,
            complete: reason.is_none(),
            reason,
        },
    }
}

fn report_from(kind: ReportKind, snapshot: &MetricsSnapshot, queue_total: Option<u64>) -> Report {
    let available = snapshot.source_state.is_ok();
    let categories = kind
        .categories()
        .iter()
        .map(|(name, sources)| ReportCategory {
            name: (*name).to_owned(),
            sources: sources.iter().map(|s| (*s).to_owned()).collect(),
            value: if available {
                sum_present(sources, &snapshot.counters)
            } else {
                None
            },
        })
        .collect();
    Report {
        kind: kind.label().to_owned(),
        source_state: snapshot.source_state.clone(),
        queue_total: if kind == ReportKind::Queue {
            queue_total
        } else {
            None
        },
        categories,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt as _;

    use super::*;
    use crate::auth::Role;
    use crate::directory::Directory;
    use crate::metrics::{BoxFuture, MetricsSource};
    use crate::stalwart::Stalwart;

    struct StubMetrics {
        snapshot: MetricsSnapshot,
        queue: Option<u64>,
    }

    impl MetricsSource for StubMetrics {
        fn scrape(&self) -> BoxFuture<'_, MetricsSnapshot> {
            Box::pin(std::future::ready(self.snapshot.clone()))
        }

        fn queue_total(&self) -> BoxFuture<'_, AppResult<u64>> {
            let queue = self.queue;
            Box::pin(std::future::ready(
                queue.ok_or_else(|| AppError::upstream("queue unavailable")),
            ))
        }
    }

    fn snapshot(source_state: SourceState, counters: &[(&str, f64)]) -> MetricsSnapshot {
        let gauges = BTreeMap::new();
        snapshot_with(source_state, counters, &gauges)
    }

    /// A snapshot with explicit gauges, so the native server gauges can be exercised.
    fn snapshot_with(
        source_state: SourceState,
        counters: &[(&str, f64)],
        gauges: &BTreeMap<String, f64>,
    ) -> MetricsSnapshot {
        MetricsSnapshot {
            source_state,
            polled_at: Utc::now(),
            counters: counters
                .iter()
                .map(|(name, value)| ((*name).to_owned(), *value))
                .collect(),
            gauges: gauges.clone(),
        }
    }

    fn gauges(entries: &[(&str, f64)]) -> BTreeMap<String, f64> {
        entries
            .iter()
            .map(|(name, value)| ((*name).to_owned(), *value))
            .collect()
    }

    fn row(
        polled_at: DateTime<Utc>,
        counters: &[(&str, f64)],
        reset: bool,
        gap: bool,
    ) -> SampleRow {
        let gauges = BTreeMap::new();
        row_with(polled_at, counters, &gauges, "ok", reset, gap)
    }

    /// A stored sample with explicit gauges and source state.
    fn row_with(
        polled_at: DateTime<Utc>,
        counters: &[(&str, f64)],
        gauges: &BTreeMap<String, f64>,
        source_state: &str,
        reset: bool,
        gap: bool,
    ) -> SampleRow {
        let counters: BTreeMap<String, f64> = counters
            .iter()
            .map(|(name, value)| ((*name).to_owned(), *value))
            .collect();
        SampleRow {
            polled_at,
            source_state: source_state.to_owned(),
            source_reason: None,
            counters: serde_json::to_value(counters).unwrap(),
            gauges: serde_json::to_value(gauges).unwrap(),
            expected_interval_seconds: 60,
            reset_detected: reset,
            gap_detected: gap,
        }
    }

    fn state_with(source: Arc<dyn MetricsSource>) -> Arc<AdminState> {
        let settings = crate::config::test_settings();
        let stalwart = Stalwart::new(&settings.stalwart).unwrap();
        Arc::new(AdminState {
            stalwart,
            directory: Directory::default(),
            metrics: source,
            local_admin: None,
            sso: None,
            login_limiter: crate::auth::local::LoginLimiter::default(),
            db: sqlx::postgres::PgPoolOptions::new()
                .connect_lazy_with(sqlx::postgres::PgConnectOptions::new()),
            settings,
        })
    }

    fn operator(role: Role) -> Operator {
        Operator {
            delegation: None,
            user_id: 0,
            login: "tester".into(),
            name: "Tester".into(),
            role,
            csrf_token: "csrf".into(),
            ip: None,
        }
    }

    fn test_router(state: Arc<AdminState>) -> axum::Router {
        router().with_state(state)
    }

    #[test]
    fn native_exposition_projects_overview_history_and_reports() {
        let (counters, gauges) =
            crate::metrics::parse_prometheus(include_str!("metrics-native.prom"));
        let now = Utc::now();
        let snapshot = MetricsSnapshot {
            source_state: SourceState::Ok,
            polled_at: now,
            counters: counters.clone(),
            gauges: gauges.clone(),
        };
        let overview = overview_from(&snapshot, Some(0));
        assert_eq!(overview.server.users, Some(42.0));
        assert_eq!(overview.server.domains, Some(2.0));
        assert_eq!(overview.server.memory_bytes, Some(2_097_152.0));
        assert_eq!(overview.server.smtp_connections, Some(0.0));
        assert_eq!(overview.server.imap_connections, None);
        assert_eq!(overview.delivered.value, Some(10.0));
        assert_eq!(overview.activity.imap_appended.value, Some(7.0));
        assert_eq!(overview.queue_total, Some(0));
        let row = SampleRow {
            polled_at: now,
            source_state: "ok".to_owned(),
            source_reason: None,
            counters: serde_json::to_value(counters).unwrap(),
            gauges: serde_json::to_value(gauges).unwrap(),
            expected_interval_seconds: 60,
            reset_detected: false,
            gap_detected: false,
        };
        let series = series_from(&[row], Window::H24, now);
        assert_eq!(series.points[0].delivered, Some(10.0));
        assert_eq!(series.points[0].imap_appended, Some(7.0));
        assert_eq!(series.points[0].memory_bytes, Some(2_097_152.0));
        for (kind, category, expected) in [
            (ReportKind::Spam, "ingested_spam", 5.0),
            (ReportKind::Blocked, "ip_blocked", 2.0),
            (ReportKind::Errors, "smtp_errors", 3.0),
            (ReportKind::Queue, "messages_queued", 4.0),
        ] {
            let report = report_from(kind, &snapshot, Some(0));
            assert_eq!(
                report
                    .categories
                    .iter()
                    .find(|c| c.name == category)
                    .unwrap()
                    .value,
                Some(expected)
            );
        }
        let queue = report_from(ReportKind::Queue, &snapshot, Some(0));
        assert_eq!(queue.queue_total, Some(0));
        assert_eq!(
            queue
                .categories
                .iter()
                .find(|c| c.name == "back_pressure")
                .unwrap()
                .value,
            None
        );
    }

    #[test]
    fn spam_total_excludes_classification_and_training_attempts() {
        let overview = overview_from(
            &snapshot(
                SourceState::Ok,
                &[
                    ("stalwart_message_ingest_spam_total", 5.0),
                    ("stalwart_spam_classify_total", 100.0),
                    ("stalwart_spam_train_total", 50.0),
                ],
            ),
            None,
        );
        assert_eq!(overview.spam.value, Some(5.0));
        assert_eq!(
            overview.spam.sources,
            vec!["stalwart_message_ingest_spam_total"]
        );
        let only_checks = overview_from(
            &snapshot(SourceState::Ok, &[("stalwart_spam_classify_total", 100.0)]),
            None,
        );
        assert_eq!(only_checks.spam.value, None);
    }

    #[tokio::test]
    async fn overview_groups_counters_and_native_queue_total() {
        let source = Arc::new(StubMetrics {
            snapshot: snapshot(
                SourceState::Ok,
                &[
                    ("stalwart_delivery_delivered_total", 4.0),
                    ("stalwart_security_ip_blocked_total", 2.0),
                ],
            ),
            queue: Some(3),
        });
        let state = state_with(source);
        let Json(overview) = overview(State(state), operator(Role::Admin)).await.unwrap();
        assert_eq!(overview.queue_total, Some(3));
        assert_eq!(overview.delivered.value, Some(4.0));
        assert_eq!(overview.blocked.value, Some(2.0));
        // `failed`'s counters are absent from the exposition: unknown, not an invented zero.
        assert_eq!(overview.failed.value, None);
        assert!(overview.source_state.is_ok());
    }

    #[tokio::test]
    async fn overview_does_not_invent_zeros_for_absent_counters() {
        // A 200 body that parsed to no series (a proxy login page) must never be summarized as
        // real zeros while mail keeps flowing.
        let source = Arc::new(StubMetrics {
            snapshot: snapshot(SourceState::Ok, &[]),
            queue: Some(0),
        });
        let state = state_with(source);
        let Json(overview) = overview(State(state), operator(Role::Admin)).await.unwrap();
        for (name, group) in [
            ("delivered", &overview.delivered),
            ("failed", &overview.failed),
            ("spam", &overview.spam),
            ("blocked", &overview.blocked),
        ] {
            assert_eq!(group.value, None, "{name} must not be a faked zero");
        }
        // An `ok` source with no gauge or activity series must not summarize them as zeros.
        assert_eq!(
            [
                overview.server.users,
                overview.server.domains,
                overview.server.memory_bytes,
                overview.server.smtp_connections,
                overview.server.imap_connections,
                overview.server.delivery_connections,
                overview.server.http_connections,
                overview.server.pop3_connections,
                overview.server.sieve_connections,
            ],
            [None; 9],
            "absent server gauges must not be a faked zero"
        );
        assert_eq!(
            [
                overview.activity.imap_appended.value,
                overview.activity.auth_success.value,
                overview.activity.auth_failed.value,
                overview.activity.jmap_calls.value,
            ],
            [None; 4],
            "absent activity counters must not be a faked zero"
        );
    }

    #[tokio::test]
    async fn overview_unavailable_source_has_no_faked_zero() {
        let source = Arc::new(StubMetrics {
            snapshot: snapshot(SourceState::Disabled, &[]),
            queue: None,
        });
        let state = state_with(source);
        let Json(overview) = overview(State(state), operator(Role::MailSupport))
            .await
            .unwrap();
        assert_eq!(overview.queue_total, None);
        assert_eq!(overview.blocked.value, None);
        assert!(matches!(overview.source_state, SourceState::Disabled));
    }

    /// The native exposition carries IMAP appends, authentication outcomes and JMAP calls as
    /// counters plus server gauges; the overview must expose exactly those emitted names instead
    /// of dropping them from the response.
    #[tokio::test]
    async fn overview_exposes_native_activity_and_server_gauges() {
        let source = Arc::new(StubMetrics {
            snapshot: snapshot_with(
                SourceState::Ok,
                &[
                    ("stalwart_message_ingest_imap_append_total", 123.0),
                    ("stalwart_auth_success_total", 12.0),
                    ("stalwart_auth_failed_total", 2.0),
                    ("stalwart_jmap_method_call_total", 42.0),
                ],
                &gauges(&[
                    ("stalwart_users", 42.0),
                    ("stalwart_domains", 1.0),
                    ("stalwart_server_memory_bytes", 2_097_152.0),
                    ("stalwart_smtp_active_connections", 0.0),
                    ("stalwart_imap_active_connections", 0.0),
                    ("stalwart_delivery_active_connections", 0.0),
                    ("stalwart_http_active_connections", 2.0),
                    ("stalwart_pop3_active_connections", 0.0),
                    ("stalwart_sieve_active_connections", 0.0),
                ]),
            ),
            queue: Some(0),
        });
        let state = state_with(source);
        let Json(overview) = overview(State(state), operator(Role::Admin)).await.unwrap();
        assert_eq!(overview.activity.imap_appended.value, Some(123.0));
        assert_eq!(overview.activity.auth_success.value, Some(12.0));
        assert_eq!(overview.activity.auth_failed.value, Some(2.0));
        assert_eq!(overview.activity.jmap_calls.value, Some(42.0));
        assert_eq!(overview.server.users, Some(42.0));
        assert_eq!(overview.server.domains, Some(1.0));
        assert_eq!(overview.server.memory_bytes, Some(2_097_152.0));
        assert_eq!(overview.server.http_connections, Some(2.0));
    }

    /// A gauge the server genuinely emitted as `0` (no active connection) is preserved as a real
    /// zero, distinct from an absent gauge (`null`).
    #[tokio::test]
    async fn overview_preserves_a_real_zero_gauge() {
        let source = Arc::new(StubMetrics {
            snapshot: snapshot_with(
                SourceState::Ok,
                &[],
                &gauges(&[("stalwart_smtp_active_connections", 0.0)]),
            ),
            queue: None,
        });
        let state = state_with(source);
        let Json(overview) = overview(State(state), operator(Role::Admin)).await.unwrap();
        assert_eq!(overview.server.smtp_connections, Some(0.0));
        // A gauge the exposition did not carry stays unknown, not zero.
        assert_eq!(overview.server.imap_connections, None);
    }

    /// When delivery counters are absent, they stay unknown while the
    /// counters the server did emit are reported — absence is never a fabricated zero.
    #[tokio::test]
    async fn overview_absent_delivery_does_not_hide_available_counters() {
        let source = Arc::new(StubMetrics {
            snapshot: snapshot_with(
                SourceState::Ok,
                &[
                    ("stalwart_message_ingest_imap_append_total", 5.0),
                    ("stalwart_auth_success_total", 3.0),
                    ("stalwart_auth_failed_total", 1.0),
                ],
                &gauges(&[("stalwart_users", 7.0)]),
            ),
            queue: None,
        });
        let state = state_with(source);
        let Json(overview) = overview(State(state), operator(Role::Admin)).await.unwrap();
        // Delivery counters are absent from this exposition.
        assert_eq!(overview.delivered.value, None);
        assert_eq!(overview.activity.imap_appended.value, Some(5.0));
        assert_eq!(overview.server.users, Some(7.0));
    }

    /// A source that is not `ok` reports every activity counter and server gauge as `null`, even
    /// when the raw maps still hold stale series.
    #[tokio::test]
    async fn overview_unavailable_source_nulls_activity_and_gauges() {
        let source = Arc::new(StubMetrics {
            snapshot: snapshot_with(
                SourceState::Unavailable {
                    reason: "down".into(),
                },
                &[
                    ("stalwart_message_ingest_imap_append_total", 5.0),
                    ("stalwart_auth_success_total", 3.0),
                    ("stalwart_auth_failed_total", 1.0),
                    ("stalwart_jmap_method_call_total", 9.0),
                ],
                &gauges(&[
                    ("stalwart_users", 7.0),
                    ("stalwart_server_memory_bytes", 100.0),
                ]),
            ),
            queue: None,
        });
        let state = state_with(source);
        let Json(overview) = overview(State(state), operator(Role::Admin)).await.unwrap();
        assert_eq!(overview.activity.imap_appended.value, None);
        assert_eq!(overview.activity.auth_success.value, None);
        assert_eq!(overview.activity.auth_failed.value, None);
        assert_eq!(overview.activity.jmap_calls.value, None);
        assert_eq!(overview.server.users, None);
        assert_eq!(overview.server.memory_bytes, None);
    }

    #[tokio::test]
    async fn spam_report_lists_real_categories() {
        let source = Arc::new(StubMetrics {
            snapshot: snapshot(
                SourceState::Ok,
                &[
                    ("stalwart_message_ingest_spam_total", 5.0),
                    ("stalwart_spam_dnsbl_error_total", 2.0),
                ],
            ),
            queue: None,
        });
        let state = state_with(source);
        let Json(report) = reports(
            State(state),
            operator(Role::Operator),
            Path("spam".to_owned()),
        )
        .await
        .unwrap();
        assert_eq!(report.kind, "spam");
        let classified = report
            .categories
            .iter()
            .find(|c| c.name == "ingested_spam")
            .unwrap();
        assert_eq!(classified.value, Some(5.0));
        let filter_errors = report
            .categories
            .iter()
            .find(|c| c.name == "filter_errors")
            .unwrap();
        assert_eq!(filter_errors.value, Some(2.0));
        assert!(report.queue_total.is_none());
    }

    #[tokio::test]
    async fn queue_report_uses_native_total_and_is_null_when_the_query_fails() {
        let with_total = Arc::new(StubMetrics {
            snapshot: snapshot(
                SourceState::Unavailable {
                    reason: "down".into(),
                },
                &[],
            ),
            queue: Some(9),
        });
        let Json(report) = reports(
            State(state_with(with_total)),
            operator(Role::Admin),
            Path("queue".to_owned()),
        )
        .await
        .unwrap();
        // The native queue count is independent of the Prometheus source.
        assert_eq!(report.queue_total, Some(9));
        assert!(report.categories.iter().all(|c| c.value.is_none()));

        let no_total = Arc::new(StubMetrics {
            snapshot: snapshot(SourceState::Ok, &[]),
            queue: None,
        });
        let Json(report) = reports(
            State(state_with(no_total)),
            operator(Role::Admin),
            Path("queue".to_owned()),
        )
        .await
        .unwrap();
        assert_eq!(report.queue_total, None);
    }

    #[tokio::test]
    async fn unknown_report_kind_is_not_found() {
        let source = Arc::new(StubMetrics {
            snapshot: snapshot(SourceState::Ok, &[]),
            queue: None,
        });
        let error = reports(
            State(state_with(source)),
            operator(Role::Admin),
            Path("nonsense".to_owned()),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code(), "not_found");
    }

    #[test]
    fn series_reports_points_and_coverage() {
        let now = Utc::now();
        let rows = vec![
            row(
                now - Duration::minutes(2),
                &[("stalwart_delivery_delivered_total", 10.0)],
                false,
                false,
            ),
            row(
                now - Duration::minutes(1),
                &[("stalwart_delivery_delivered_total", 15.0)],
                false,
                false,
            ),
        ];
        let series = series_from(&rows, Window::H24, now);
        assert_eq!(series.window, "24h");
        assert_eq!(series.points.len(), 2);
        assert_eq!(series.points[1].delivered, Some(15.0));
        assert_eq!(series.coverage.sample_count, 2);
        assert!(!series.coverage.complete);
        assert_eq!(series.coverage.reason, Some(CoverageReason::Partial));
    }

    /// Stored history rebuilds activity counters and gauges from the row's own maps; the reset
    /// and gap flags travel with the point so a series reader never smooths over them.
    #[test]
    fn series_reads_activity_and_gauges_from_stored_rows() {
        let now = Utc::now();
        let rows = vec![row_with(
            now - Duration::minutes(1),
            &[
                ("stalwart_message_ingest_imap_append_total", 123.0),
                ("stalwart_auth_success_total", 12.0),
                ("stalwart_auth_failed_total", 2.0),
                ("stalwart_jmap_method_call_total", 42.0),
            ],
            &gauges(&[("stalwart_server_memory_bytes", 2_097_152.0)]),
            "ok",
            true,
            false,
        )];
        let series = series_from(&rows, Window::H24, now);
        let point = &series.points[0];
        assert_eq!(point.imap_appended, Some(123.0));
        assert_eq!(point.auth_success, Some(12.0));
        assert_eq!(point.auth_failed, Some(2.0));
        assert_eq!(point.jmap_calls, Some(42.0));
        assert_eq!(point.memory_bytes, Some(2_097_152.0));
        assert!(point.reset_detected);
        assert!(!point.gap_detected);
        assert!(
            series.coverage.reason.is_some(),
            "the reset breaks the window"
        );
    }

    /// An unreadable sample inside a window nulls every point value, gauges included; a value the
    /// exposition really emitted as `0` survives.
    #[test]
    fn series_unavailable_row_nulls_values_but_keeps_a_real_zero() {
        let now = Utc::now();
        let unavailable = row_with(
            now - Duration::minutes(1),
            &[("stalwart_auth_failed_total", 2.0)],
            &gauges(&[("stalwart_server_memory_bytes", 100.0)]),
            "unavailable",
            false,
            false,
        );
        let series = series_from(&[unavailable], Window::H24, now);
        let point = &series.points[0];
        assert_eq!(point.auth_failed, None);
        assert_eq!(point.memory_bytes, None);

        let real_zero = row_with(
            now - Duration::minutes(1),
            &[("stalwart_auth_failed_total", 0.0)],
            &gauges(&[("stalwart_server_memory_bytes", 0.0)]),
            "ok",
            false,
            false,
        );
        let series = series_from(&[real_zero], Window::H24, now);
        assert_eq!(series.points[0].auth_failed, Some(0.0));
        assert_eq!(series.points[0].memory_bytes, Some(0.0));
    }

    /// The regression this change closes: an available source carrying IMAP-only activity and
    /// server gauges must serialize those fields into the overview and the series, not omit them.
    #[test]
    fn serialized_overview_and_series_carry_native_fields() {
        let now = Utc::now();
        let overview = overview_from(
            &snapshot_with(
                SourceState::Ok,
                &[
                    ("stalwart_message_ingest_imap_append_total", 123.0),
                    ("stalwart_auth_failed_total", 2.0),
                ],
                &gauges(&[
                    ("stalwart_users", 42.0),
                    ("stalwart_smtp_active_connections", 0.0),
                ]),
            ),
            None,
        );
        let json = serde_json::to_value(&overview).unwrap();
        assert_eq!(json["activity"]["imap_appended"]["value"], 123.0);
        assert_eq!(json["activity"]["auth_failed"]["value"], 2.0);
        assert_eq!(json["server"]["users"], 42.0);
        assert_eq!(json["server"]["smtp_connections"], 0.0);

        let rows = vec![row_with(
            now - Duration::minutes(1),
            &[("stalwart_message_ingest_imap_append_total", 123.0)],
            &gauges(&[("stalwart_server_memory_bytes", 2_097_152.0)]),
            "ok",
            false,
            false,
        )];
        let series = series_from(&rows, Window::H24, now);
        let json = serde_json::to_value(&series).unwrap();
        assert_eq!(json["points"][0]["imap_appended"], 123.0);
        assert_eq!(json["points"][0]["memory_bytes"], 2_097_152.0);
        assert_eq!(json["points"][0]["reset_detected"], false);
        assert_eq!(json["points"][0]["gap_detected"], false);
    }

    #[test]
    fn coverage_reason_names_what_breaks_the_window() {
        let now = Utc::now();
        let at = now - Duration::minutes(1);

        // A reset inside a full window is not "partial": the reason names the reset.
        let reset = series_from(
            &[row(
                at,
                &[("stalwart_delivery_delivered_total", 5.0)],
                true,
                false,
            )],
            Window::H24,
            now,
        );
        assert!(!reset.coverage.complete);
        assert_eq!(reset.coverage.reason, Some(CoverageReason::Reset));

        let gap = series_from(
            &[row(
                at,
                &[("stalwart_delivery_delivered_total", 5.0)],
                false,
                true,
            )],
            Window::H24,
            now,
        );
        assert_eq!(gap.coverage.reason, Some(CoverageReason::Gap));

        let mut unavailable_row = row(at, &[], false, false);
        unavailable_row.source_state = "unavailable".to_owned();
        unavailable_row.source_reason = Some("down".to_owned());
        let unavailable = series_from(&[unavailable_row], Window::H24, now);
        assert_eq!(
            unavailable.coverage.reason,
            Some(CoverageReason::Unavailable)
        );

        let partial = series_from(
            &[row(
                at,
                &[("stalwart_delivery_delivered_total", 5.0)],
                false,
                false,
            )],
            Window::H24,
            now,
        );
        assert_eq!(partial.coverage.reason, Some(CoverageReason::Partial));

        // A short-but-clean window is partial, never a contradictory "complete".
        assert!(partial.coverage.sample_count < partial.coverage.expected_samples);
    }

    #[test]
    fn metrics_are_visible_to_every_role() {
        for role in Role::all() {
            assert!(role.allows(Capability::ViewMetrics), "{role:?}");
        }
    }

    #[tokio::test]
    async fn metrics_routes_are_registered_behind_the_session_check() {
        let state = state_with(Arc::new(StubMetrics {
            snapshot: snapshot(SourceState::Ok, &[]),
            queue: Some(0),
        }));
        let app = test_router(state);
        for path in [
            "/metrics/overview",
            "/metrics/series",
            "/metrics/reports/spam",
        ] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
        let missing = app
            .oneshot(
                Request::builder()
                    .uri("/metrics/report")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }
}
