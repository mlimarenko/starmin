//! Stalwart metrics source and the panel-owned history built from it.
//!
//! The panel reads Stalwart's community Prometheus endpoint (`GET <base>/metrics/prometheus`)
//! and stores its own samples, because Stalwart exposes no bounded history of its own. The
//! endpoint is read as text and parsed defensively: a malformed line is skipped, never failing
//! the whole scrape.
//!
//! Two facts drive the schema:
//!
//! * A successful scrape that carries no series at all is a proxy login page or a single-page-app
//!   fallback, never a real zero: it is reported `unavailable`. Likewise a group whose raw
//!   counters are all absent is reported as unknown (`null`), never a faked zero.
//! * Counters are cumulative and reset with the process. The panel records the scraped values
//!   verbatim and marks a reset (a counter decreased) or a gap (more than two intervals
//!   between samples) so a series reader never smooths over them.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use base64::Engine as _;
use chrono::{DateTime, Utc};
use reqwest::header::{AUTHORIZATION, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;
use url::Url;
use utoipa::ToSchema;

use crate::app::AdminState;
use crate::config::{MetricsSettings, StalwartSettings, read_secret};
use crate::error::{AppError, AppResult};
use crate::stalwart::Stalwart;

/// Minimal boxed future so the source can be a `dyn` trait object.
pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// State of the Prometheus source, carried through the API instead of a numeric placeholder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum SourceState {
    /// The scrape succeeded and the counters below are the server's own.
    Ok,
    /// The endpoint could not be read (connection, timeout, non-success status).
    Unavailable { reason: String },
    /// Stalwart rejected the configured credentials.
    AuthFailed,
    /// Stalwart has no Prometheus endpoint enabled (HTTP 404).
    Disabled,
}

impl SourceState {
    /// Stable database/API label.
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Unavailable { .. } => "unavailable",
            Self::AuthFailed => "auth_failed",
            Self::Disabled => "disabled",
        }
    }

    /// Rebuild from the stored label; the reason only exists for `unavailable`.
    pub(crate) fn from_label(label: &str, reason: Option<String>) -> Self {
        match label {
            "ok" => Self::Ok,
            "auth_failed" => Self::AuthFailed,
            "disabled" => Self::Disabled,
            _ => Self::Unavailable {
                reason: reason.unwrap_or_default(),
            },
        }
    }

    /// True when the counters below are trustworthy.
    pub(crate) fn is_ok(&self) -> bool {
        matches!(self, Self::Ok)
    }
}

/// One scrape of the Prometheus endpoint.
#[derive(Debug, Clone)]
pub(crate) struct MetricsSnapshot {
    pub(crate) source_state: SourceState,
    /// Poll time (when the panel read the endpoint), never a server-start notion.
    pub(crate) polled_at: DateTime<Utc>,
    /// Raw Prometheus counters, name -> value; only series the server actually emitted.
    pub(crate) counters: BTreeMap<String, f64>,
    /// Raw Prometheus gauges, name -> value.
    pub(crate) gauges: BTreeMap<String, f64>,
}

/// A source of Stalwart metrics: the Prometheus endpoint and the native queue count.
pub(crate) trait MetricsSource: Send + Sync {
    fn scrape(&self) -> BoxFuture<'_, MetricsSnapshot>;
    /// Total queued messages from `x:QueuedMessage/query` (`calculateTotal`), not an
    /// Enterprise-only gauge.
    fn queue_total(&self) -> BoxFuture<'_, AppResult<u64>>;
}

/// Production source: an HTTP client for the Prometheus endpoint plus the JMAP client.
pub(crate) struct Metrics {
    client: MetricsClient,
    stalwart: Stalwart,
}

impl Metrics {
    pub(crate) fn new(
        cfg: &MetricsSettings,
        stalwart_cfg: &StalwartSettings,
        stalwart: Stalwart,
    ) -> std::io::Result<Self> {
        Ok(Self {
            client: MetricsClient::new(cfg, stalwart_cfg)?,
            stalwart,
        })
    }
}

impl MetricsSource for Metrics {
    fn scrape(&self) -> BoxFuture<'_, MetricsSnapshot> {
        Box::pin(self.client.scrape())
    }

    fn queue_total(&self) -> BoxFuture<'_, AppResult<u64>> {
        Box::pin(queue_total(&self.stalwart))
    }
}

/// HTTP client for one Prometheus endpoint, built once at start-up.
pub(crate) struct MetricsClient {
    http: reqwest::Client,
    url: Url,
    auth: Option<HeaderValue>,
}

impl MetricsClient {
    pub(crate) fn new(cfg: &MetricsSettings, stalwart: &StalwartSettings) -> std::io::Result<Self> {
        let url = cfg.endpoint(&stalwart.base_url)?;
        let auth = match (&cfg.username, &cfg.password_file) {
            (Some(user), Some(file)) => Some(basic_auth(user, &read_secret(file)?)),
            (None, None) => None,
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "metrics.username and metrics.password_file must be set together",
                ));
            }
        };
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("starmin/", env!("CARGO_PKG_VERSION")));
        // Same split-horizon handling as the JMAP client: connect elsewhere, verify the name.
        if let (Some(addr), Some(host)) = (stalwart.connect_to, url.host_str()) {
            builder = builder.resolve(host, addr);
        }
        Ok(Self {
            http: builder.build().map_err(std::io::Error::other)?,
            url,
            auth,
        })
    }

    /// Read the endpoint once; transport, auth and disabled states are all represented, never
    /// collapsed into an empty (zero) snapshot.
    pub(crate) async fn scrape(&self) -> MetricsSnapshot {
        let requested_at = Utc::now();
        let mut request = self.http.get(self.url.clone());
        if let Some(auth) = &self.auth {
            request = request.header(AUTHORIZATION, auth.clone());
        }
        let response = match request.send().await {
            Ok(response) => response,
            Err(e) => {
                tracing::warn!(error = %e, "metrics scrape failed");
                return empty(
                    SourceState::Unavailable { reason: reason(&e) },
                    requested_at,
                );
            }
        };
        let status = response.status();
        if let Some(state) = state_from_status(status) {
            return empty(state, requested_at);
        }
        let body = match response.text().await {
            Ok(body) => body,
            Err(e) => {
                tracing::warn!(error = %e, "metrics body could not be read");
                return empty(
                    SourceState::Unavailable {
                        reason: "the metrics endpoint body could not be read".to_owned(),
                    },
                    requested_at,
                );
            }
        };
        parsed_snapshot(&body, requested_at)
    }
}

/// Build the snapshot from a successful body. A 200 answer that carries no valid exposition line
/// — a proxy login page or SPA fallback — is `unavailable`, never an empty `ok` summarized as
/// real zeros.
fn parsed_snapshot(body: &str, polled_at: DateTime<Utc>) -> MetricsSnapshot {
    if !is_exposition(body) {
        return empty(
            SourceState::Unavailable {
                reason: "the metrics endpoint answered without a Prometheus exposition".to_owned(),
            },
            polled_at,
        );
    }
    let (counters, gauges) = parse_prometheus(body);
    MetricsSnapshot {
        source_state: SourceState::Ok,
        polled_at,
        counters,
        gauges,
    }
}

/// True when the body carries a Prometheus metadata declaration: a named `# TYPE` or `# HELP`
/// line. A `# TYPE`/`# HELP` family header is emitted by every real Prometheus endpoint, while a
/// proxy login page, an SPA fallback or a plain error body has none. A bare sample line must not
/// qualify on its own: `Forbidden 403` and a pretty-printed JSON body (`"total": 42`) both have a
/// whitespace-separated numeric token, so accepting "any line whose last token parses as a float"
/// would report a garbage series as a healthy `ok` source with no warning.
fn is_exposition(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        let rest = line
            .strip_prefix("# TYPE ")
            .or_else(|| line.strip_prefix("# HELP "));
        rest.is_some_and(|rest| rest.split_once(char::is_whitespace).is_some())
    })
}

fn basic_auth(user: &str, password: &str) -> HeaderValue {
    let token = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
    let mut value =
        HeaderValue::from_str(&format!("Basic {token}")).expect("base64 is a valid header value");
    value.set_sensitive(true);
    value
}

/// A short, non-secret description of a transport failure (never the URL or credentials).
fn reason(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "the metrics endpoint timed out".to_owned()
    } else if e.is_connect() {
        "the metrics endpoint could not be reached".to_owned()
    } else {
        "the metrics endpoint request failed".to_owned()
    }
}

/// Classify an HTTP status: `None` means the body is a successful exposition to parse.
fn state_from_status(status: reqwest::StatusCode) -> Option<SourceState> {
    if matches!(
        status,
        reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN
    ) {
        Some(SourceState::AuthFailed)
    } else if status == reqwest::StatusCode::NOT_FOUND {
        Some(SourceState::Disabled)
    } else if status.is_success() {
        None
    } else {
        Some(SourceState::Unavailable {
            reason: format!("the metrics endpoint answered HTTP {status}"),
        })
    }
}

fn empty(source_state: SourceState, polled_at: DateTime<Utc>) -> MetricsSnapshot {
    MetricsSnapshot {
        source_state,
        polled_at,
        counters: BTreeMap::new(),
        gauges: BTreeMap::new(),
    }
}

/// The declared type of a Prometheus family, used to split counters from gauges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MetricKind {
    Counter,
    Gauge,
    Histogram,
    Summary,
    Other,
}

impl MetricKind {
    fn parse(word: &str) -> Self {
        match word {
            "counter" => Self::Counter,
            "gauge" => Self::Gauge,
            "histogram" => Self::Histogram,
            "summary" => Self::Summary,
            _ => Self::Other,
        }
    }
}

/// Parse the Prometheus text exposition into counters and gauges.
///
/// `# TYPE` lines decide the family; histogram and summary samples (and any `_bucket`/`_sum`/
/// `_count` line) are not counters. Series without a declared type are kept as counters, and a
/// malformed line is skipped — the rest of the scrape is still stored.
pub(crate) fn parse_prometheus(text: &str) -> (BTreeMap<String, f64>, BTreeMap<String, f64>) {
    let mut kinds: BTreeMap<&str, MetricKind> = BTreeMap::new();
    let mut counters = BTreeMap::new();
    let mut gauges = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("# TYPE ") {
            if let Some((name, kind)) = rest.split_once(char::is_whitespace) {
                kinds.insert(name.trim(), MetricKind::parse(kind.trim()));
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = parse_sample(line) else {
            continue;
        };
        match kinds.get(name) {
            Some(MetricKind::Gauge) => {
                gauges.insert(name.to_owned(), value);
            }
            Some(MetricKind::Histogram | MetricKind::Summary) => {}
            Some(MetricKind::Counter | MetricKind::Other) | None => {
                if is_histogram_suffix(name) {
                    continue;
                }
                counters.insert(name.to_owned(), value);
            }
        }
    }
    (counters, gauges)
}

/// `<name>{label="…"} value` or `<name> value`; malformed lines yield `None`.
fn parse_sample(line: &str) -> Option<(&str, f64)> {
    let (name, value) = match line.rfind('}') {
        Some(idx) => (&line[..=idx], &line[idx + 1..]),
        None => line.split_once(char::is_whitespace)?,
    };
    let value: f64 = value.trim().parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let name = name.split('{').next()?;
    is_metric_name(name).then_some((name, value))
}

/// The Prometheus metric-name grammar `[a-zA-Z_:][a-zA-Z0-9_:]*`.
fn is_metric_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' || first == ':' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
}

fn is_histogram_suffix(name: &str) -> bool {
    name.ends_with("_bucket") || name.ends_with("_sum") || name.ends_with("_count")
}

/// Total queued messages, read from `x:QueuedMessage/query` (`calculateTotal`), never a gauge.
pub(crate) async fn queue_total(stalwart: &Stalwart) -> AppResult<u64> {
    let query = stalwart
        .manage(
            "x:QueuedMessage/query",
            json!({ "filter": {}, "calculateTotal": true }),
        )
        .await?;
    total_of(&query)
}

/// The `total` of a query response; a missing total is an upstream error, not a zero.
fn total_of(query: &Value) -> AppResult<u64> {
    query["total"]
        .as_u64()
        .ok_or_else(|| AppError::upstream("x:QueuedMessage/query returned no total"))
}

/// Identity of the scraped instance, so resets are detected per instance.
pub(crate) fn server_id(base_url: &Url) -> String {
    base_url.as_str().trim_end_matches('/').to_owned()
}

/// A stored sample, as read by the series, trend and reset-detection queries.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct SampleRow {
    pub(crate) polled_at: DateTime<Utc>,
    pub(crate) source_state: String,
    pub(crate) source_reason: Option<String>,
    pub(crate) counters: Value,
    /// Raw Prometheus gauges, name -> value; stored verbatim at scrape time.
    pub(crate) gauges: Value,
    pub(crate) expected_interval_seconds: i32,
    pub(crate) reset_detected: bool,
    pub(crate) gap_detected: bool,
}

impl SampleRow {
    /// The row's counter map (a malformed stored value is treated as empty).
    pub(crate) fn counters(&self) -> BTreeMap<String, f64> {
        serde_json::from_value(self.counters.clone()).unwrap_or_default()
    }

    /// The row's gauge map (a malformed stored value is treated as empty).
    pub(crate) fn gauges(&self) -> BTreeMap<String, f64> {
        serde_json::from_value(self.gauges.clone()).unwrap_or_default()
    }

    pub(crate) fn state(&self) -> SourceState {
        SourceState::from_label(&self.source_state, self.source_reason.clone())
    }
}

/// Scrape once, persist the sample, flag resets/gaps, record a state transition and prune.
async fn sample_once(state: &AdminState) -> AppResult<()> {
    let server_id = server_id(&state.settings.stalwart.base_url);
    let interval = i32::try_from(
        state
            .settings
            .stalwart
            .metrics
            .scrape_interval_seconds
            .max(5),
    )
    .unwrap_or(i32::MAX);
    let previous: Option<SampleRow> = sqlx::query_as(
        "SELECT polled_at, source_state, source_reason, counters, gauges, \
         expected_interval_seconds, reset_detected, gap_detected FROM metrics_samples \
         WHERE server_id = $1 ORDER BY polled_at DESC, id DESC LIMIT 1",
    )
    .bind(&server_id)
    .fetch_optional(&state.db)
    .await?;

    let snapshot = state.metrics.scrape().await;
    let reset_detected = previous
        .as_ref()
        .is_some_and(|previous| counters_decreased(&previous.counters(), &snapshot.counters));
    let gap_detected = previous
        .as_ref()
        .is_some_and(|previous| gap_between(previous.polled_at, snapshot.polled_at, interval));

    sqlx::query(
        "INSERT INTO metrics_samples (polled_at, server_id, source_state, source_reason, \
         counters, gauges, expected_interval_seconds, reset_detected, gap_detected) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(snapshot.polled_at)
    .bind(&server_id)
    .bind(snapshot.source_state.as_str())
    .bind(reason_of(&snapshot.source_state))
    .bind(serde_json::to_value(&snapshot.counters).map_err(AppError::internal)?)
    .bind(serde_json::to_value(&snapshot.gauges).map_err(AppError::internal)?)
    .bind(interval)
    .bind(reset_detected)
    .bind(gap_detected)
    .execute(&state.db)
    .await?;

    // A sample is an internal observational write, not an operator action: it is recorded only
    // on a source-state transition (and on the first sample), never once per scrape, so the
    // audit log stays readable while the history records every scrape.
    let previous_label = previous.as_ref().map(|p| p.source_state.clone());
    record_transition(&state.db, &server_id, previous_label.as_deref(), &snapshot).await?;

    sqlx::query("DELETE FROM metrics_samples WHERE polled_at < now() - make_interval(days => $1)")
        .bind(
            i32::try_from(state.settings.stalwart.metrics.history_days.max(1)).unwrap_or(i32::MAX),
        )
        .execute(&state.db)
        .await?;
    Ok(())
}

/// A counter that decreased since the previous sample means the server restarted.
fn counters_decreased(previous: &BTreeMap<String, f64>, current: &BTreeMap<String, f64>) -> bool {
    current
        .iter()
        .any(|(name, value)| previous.get(name).is_some_and(|&old| *value < old))
}

/// More than two intervals between samples is a scrape gap.
fn gap_between(previous: DateTime<Utc>, current: DateTime<Utc>, interval_seconds: i32) -> bool {
    current.signed_duration_since(previous)
        > chrono::Duration::seconds(i64::from(interval_seconds) * 2)
}

fn reason_of(state: &SourceState) -> Option<&str> {
    match state {
        SourceState::Unavailable { reason } => Some(reason.as_str()),
        _ => None,
    }
}

async fn record_transition(
    db: &PgPool,
    server_id: &str,
    previous: Option<&str>,
    snapshot: &MetricsSnapshot,
) -> AppResult<()> {
    let current = snapshot.source_state.as_str();
    if previous == Some(current) {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO audit_log (actor, actor_name, action, target, details, outcome) \
         VALUES ('system', 'metrics', 'metrics.sample', $1, $2, 'ok')",
    )
    .bind(server_id)
    .bind(json!({
        "source_state": current,
        "previous": previous,
        "reason": reason_of(&snapshot.source_state),
    }))
    .execute(db)
    .await?;
    Ok(())
}

/// Background sampler: scrape, persist, flag, prune on `scrape_interval_seconds`.
pub(crate) fn spawn_sampler(state: std::sync::Arc<AdminState>) {
    let seconds = state
        .settings
        .stalwart
        .metrics
        .scrape_interval_seconds
        .max(5);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(seconds));
        loop {
            ticker.tick().await;
            if let Err(e) = sample_once(&state).await {
                tracing::warn!(error = %e, "metrics sample could not be stored");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_threshold_does_not_overflow_for_large_stored_intervals() {
        let previous = Utc::now();
        assert!(!gap_between(
            previous,
            previous + chrono::Duration::seconds(1),
            i32::MAX
        ));
        assert!(gap_between(
            previous,
            previous + chrono::Duration::seconds(i64::from(i32::MAX) * 2 + 1),
            i32::MAX,
        ));
    }

    const EXPOSITION: &str = "\
# HELP stalwart_delivery_delivered_total Delivered recipients.
# TYPE stalwart_delivery_delivered_total counter
stalwart_delivery_delivered_total 42
# TYPE stalwart_server_memory_bytes gauge
stalwart_server_memory_bytes 1048576
# TYPE message_delivery_time histogram
message_delivery_time_bucket{le=\"0.5\"} 3
message_delivery_time_sum 1.2
message_delivery_time_count 3
stalwart_spam_classify_total 7
this line is not a metric
stalwart_delivery_rcpt_to_failed_total not-a-number
# a comment
";

    #[test]
    fn parses_counters_and_gauges_and_skips_bad_lines() {
        let (counters, gauges) = parse_prometheus(EXPOSITION);
        assert_eq!(
            counters.get("stalwart_delivery_delivered_total"),
            Some(&42.0)
        );
        assert_eq!(counters.get("stalwart_spam_classify_total"), Some(&7.0));
        assert!(
            !counters.contains_key("stalwart_delivery_rcpt_to_failed_total"),
            "malformed value skipped"
        );
        assert!(
            !counters.contains_key("message_delivery_time_count"),
            "histogram samples are not counters"
        );
        assert!(!counters.contains_key("this"), "gibberish skipped");
        assert_eq!(
            gauges.get("stalwart_server_memory_bytes"),
            Some(&1_048_576.0)
        );
        assert_eq!(gauges.len(), 1);
    }

    #[test]
    fn absent_counters_are_not_zero_filled() {
        let (counters, gauges) =
            parse_prometheus("# TYPE stalwart_security_ip_blocked_total counter\n");
        assert!(
            counters.is_empty(),
            "an absent counter must not be invented"
        );
        assert!(gauges.is_empty());
        assert_eq!(counters.get("stalwart_security_ip_blocked_total"), None);
    }

    /// A synthetic native exposition (public values, no deployment data): the parser must read
    /// the activity counters and server gauges by their emitted names, so the API can map them.
    #[test]
    fn parses_native_activity_counters_and_server_gauges() {
        const NATIVE: &str = "\
# HELP stalwart_auth_success_total Authentication successful
# TYPE stalwart_auth_success_total counter
stalwart_auth_success_total 12
# HELP stalwart_auth_failed_total Authentication failed
# TYPE stalwart_auth_failed_total counter
stalwart_auth_failed_total 2
# HELP stalwart_message_ingest_imap_append_total Message appended via IMAP
# TYPE stalwart_message_ingest_imap_append_total counter
stalwart_message_ingest_imap_append_total 123
# HELP stalwart_jmap_method_call_total JMAP method call
# TYPE stalwart_jmap_method_call_total counter
stalwart_jmap_method_call_total 48
# HELP stalwart_users Total number of users
# TYPE stalwart_users gauge
stalwart_users 42
# HELP stalwart_domains Total number of domains
# TYPE stalwart_domains gauge
stalwart_domains 1
# HELP stalwart_server_memory_bytes Server memory usage
# TYPE stalwart_server_memory_bytes gauge
stalwart_server_memory_bytes 2097152
# HELP stalwart_smtp_active_connections Active SMTP connections
# TYPE stalwart_smtp_active_connections gauge
stalwart_smtp_active_connections 0
# HELP stalwart_imap_active_connections Active IMAP connections
# TYPE stalwart_imap_active_connections gauge
stalwart_imap_active_connections 0
# HELP stalwart_delivery_active_connections Active delivery connections
# TYPE stalwart_delivery_active_connections gauge
stalwart_delivery_active_connections 0
# HELP stalwart_http_active_connections Active HTTP connections
# TYPE stalwart_http_active_connections gauge
stalwart_http_active_connections 2
# HELP stalwart_pop3_active_connections Active POP3 connections
# TYPE stalwart_pop3_active_connections gauge
stalwart_pop3_active_connections 0
# HELP stalwart_sieve_active_connections Active ManageSieve connections
# TYPE stalwart_sieve_active_connections gauge
stalwart_sieve_active_connections 0
";
        let (counters, gauges) = parse_prometheus(NATIVE);
        assert_eq!(
            counters.get("stalwart_message_ingest_imap_append_total"),
            Some(&123.0)
        );
        assert_eq!(counters.get("stalwart_auth_success_total"), Some(&12.0));
        assert_eq!(counters.get("stalwart_auth_failed_total"), Some(&2.0));
        assert_eq!(counters.get("stalwart_jmap_method_call_total"), Some(&48.0));
        assert_eq!(gauges.get("stalwart_users"), Some(&42.0));
        assert_eq!(gauges.get("stalwart_domains"), Some(&1.0));
        assert_eq!(
            gauges.get("stalwart_server_memory_bytes"),
            Some(&2_097_152.0)
        );
        // A real zero gauge is kept; it is not confused with an absent one.
        assert_eq!(gauges.get("stalwart_smtp_active_connections"), Some(&0.0));
        assert_eq!(gauges.get("stalwart_http_active_connections"), Some(&2.0));
        assert_eq!(gauges.get("stalwart_sieve_active_connections"), Some(&0.0));
        assert_eq!(gauges.get("never_emitted_gauge"), None);
    }

    #[test]
    fn a_body_without_an_exposition_is_unavailable() {
        // A 200 with a proxy login page or SPA fallback is not an exposition: treating it as an
        // ok snapshot with no series renders real-looking zeros while mail keeps flowing.
        let html = "<!doctype html>\n<html><head><title>Sign in</title></head>\n<body>Log in</body></html>\n";
        assert!(!is_exposition(html));
        let snapshot = parsed_snapshot(html, Utc::now());
        assert!(
            matches!(snapshot.source_state, SourceState::Unavailable { .. }),
            "a 200 login page must not be an ok snapshot"
        );
        assert!(snapshot.counters.is_empty() && snapshot.gauges.is_empty());

        let exposition = parsed_snapshot(EXPOSITION, Utc::now());
        assert!(exposition.source_state.is_ok());
        assert_eq!(
            exposition.counters.get("stalwart_delivery_delivered_total"),
            Some(&42.0)
        );
        assert_eq!(
            exposition.gauges.get("stalwart_server_memory_bytes"),
            Some(&1_048_576.0)
        );
    }

    #[test]
    fn a_bare_numeric_token_is_not_an_exposition() {
        // A 200 body that is not a Prometheus exposition but has a whitespace-separated numeric
        // second token — a plain-text error or a pretty-printed JSON body — must not parse into a
        // garbage series and be reported as a healthy `ok` source with no warning.
        for body in ["Forbidden 403\n", "{\n  \"total\": 42\n}\n"] {
            assert!(!is_exposition(body), "not an exposition: {body:?}");
            let snapshot = parsed_snapshot(body, Utc::now());
            assert!(
                matches!(snapshot.source_state, SourceState::Unavailable { .. }),
                "a non-exposition body must not be ok: {body:?}"
            );
            assert!(
                snapshot.counters.is_empty() && snapshot.gauges.is_empty(),
                "no garbage series from {body:?}"
            );
        }
    }

    #[tokio::test]
    async fn scrape_marks_a_200_without_a_prometheus_body_as_unavailable() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let body = "<!doctype html>\n<html><body>Sign in</body></html>\n";
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .as_bytes(),
                );
            }
        });

        let stalwart = StalwartSettings {
            base_url: "https://mail.example.com".parse().unwrap(),
            connect_to: None,
            username: "admin".into(),
            password_file: "/dev/null".into(),
            metrics: MetricsSettings::default(),
        };
        let cfg = MetricsSettings {
            url: Some(format!("http://{addr}/metrics/prometheus").parse().unwrap()),
            ..MetricsSettings::default()
        };
        let client = MetricsClient::new(&cfg, &stalwart).unwrap();
        let snapshot = client.scrape().await;
        assert!(
            matches!(snapshot.source_state, SourceState::Unavailable { .. }),
            "a 200 login page must not be an ok snapshot: {:?}",
            snapshot.source_state
        );
        assert!(snapshot.counters.is_empty() && snapshot.gauges.is_empty());
    }

    #[test]
    fn status_maps_to_source_state() {
        use reqwest::StatusCode;
        assert_eq!(
            state_from_status(StatusCode::UNAUTHORIZED),
            Some(SourceState::AuthFailed)
        );
        assert_eq!(
            state_from_status(StatusCode::FORBIDDEN),
            Some(SourceState::AuthFailed)
        );
        assert_eq!(
            state_from_status(StatusCode::NOT_FOUND),
            Some(SourceState::Disabled)
        );
        assert!(matches!(
            state_from_status(StatusCode::INTERNAL_SERVER_ERROR),
            Some(SourceState::Unavailable { .. })
        ));
        assert_eq!(state_from_status(StatusCode::OK), None);
    }

    #[test]
    fn source_state_labels_round_trip() {
        assert_eq!(SourceState::Ok.as_str(), "ok");
        assert_eq!(SourceState::AuthFailed.as_str(), "auth_failed");
        assert_eq!(SourceState::Disabled.as_str(), "disabled");
        assert_eq!(
            SourceState::Unavailable { reason: "x".into() }.as_str(),
            "unavailable"
        );
        assert!(matches!(
            SourceState::from_label("unavailable", Some("boom".into())),
            SourceState::Unavailable { reason } if reason == "boom"
        ));
        assert!(SourceState::from_label("ok", None).is_ok());
    }

    #[test]
    fn endpoint_defaults_and_validates_scheme() {
        let base: Url = "https://mail.example.com".parse().unwrap();
        let default = MetricsSettings::default();
        assert_eq!(
            default.endpoint(&base).unwrap().as_str(),
            "https://mail.example.com/metrics/prometheus"
        );
        let explicit = MetricsSettings {
            url: Some("ftp://example.com/x".parse().unwrap()),
            ..MetricsSettings::default()
        };
        assert!(explicit.endpoint(&base).is_err());
    }

    #[test]
    fn queue_total_requires_the_query_total() {
        assert_eq!(total_of(&json!({ "total": 5 })).unwrap(), 5);
        assert!(total_of(&json!({})).is_err());
    }

    #[test]
    fn detects_counter_resets_and_scrape_gaps() {
        let before = BTreeMap::from([("stalwart_delivery_delivered_total".to_owned(), 100.0)]);
        assert!(counters_decreased(
            &before,
            &BTreeMap::from([("stalwart_delivery_delivered_total".to_owned(), 3.0)])
        ));
        assert!(!counters_decreased(
            &before,
            &BTreeMap::from([("stalwart_delivery_delivered_total".to_owned(), 120.0)])
        ));
        // A counter absent from the previous sample is not a reset.
        assert!(!counters_decreased(
            &BTreeMap::new(),
            &BTreeMap::from([("stalwart_delivery_delivered_total".to_owned(), 1.0)])
        ));

        let start = Utc::now();
        assert!(!gap_between(
            start,
            start + chrono::Duration::seconds(60),
            60
        ));
        assert!(gap_between(
            start,
            start + chrono::Duration::seconds(121),
            60
        ));
    }
}
