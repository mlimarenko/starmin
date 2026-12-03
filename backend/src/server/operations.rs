//! Fixed native actions, synthetic diagnostics and bounded log projections.

use std::collections::HashSet;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};

use crate::error::{AppError, AppResult};

const CREATION_ID: &str = "operation";
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const ID_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz792013";
const BASIC_MESSAGE: &str = "From: sender@example.com\r\nTo: recipient@example.org\r\nSubject: Synthetic diagnostic\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThis is a synthetic diagnostic message.\r\n";
const GTUBE_MESSAGE: &str = "From: sender@example.com\r\nTo: recipient@example.org\r\nSubject: Synthetic diagnostic\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nXJS*C4JDBQADN1.NSBN3*2IDNEN*GTUBE-STANDARD-ANTI-UBE-TEST-EMAIL*C.34X\r\n";

fn malformed() -> AppError {
    AppError::upstream("native operation response missing or malformed; outcome unknown")
}

/// Only these eight create-only actions are exposed; application updates are excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ServerAction {
    ReloadSettings,
    ReloadTlsCertificates,
    ReloadLookupStores,
    ReloadBlockedIps,
    InvalidateCaches,
    InvalidateNegativeCaches,
    PauseMtaQueue,
    ResumeMtaQueue,
}

impl ServerAction {
    pub(crate) fn native_type(self) -> &'static str {
        match self {
            Self::ReloadSettings => "ReloadSettings",
            Self::ReloadTlsCertificates => "ReloadTlsCertificates",
            Self::ReloadLookupStores => "ReloadLookupStores",
            Self::ReloadBlockedIps => "ReloadBlockedIps",
            Self::InvalidateCaches => "InvalidateCaches",
            Self::InvalidateNegativeCaches => "InvalidateNegativeCaches",
            Self::PauseMtaQueue => "PauseMtaQueue",
            Self::ResumeMtaQueue => "ResumeMtaQueue",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ServerActionRequest {
    pub(crate) action: ServerAction,
    pub(crate) confirm: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub(crate) struct ServerActionResult {
    pub(crate) action: ServerAction,
    pub(crate) acknowledged: bool,
}

impl ServerActionRequest {
    /// Arguments for `x:Action/set`; never include update or destroy operations.
    pub(crate) fn native_arguments(&self) -> AppResult<Value> {
        if !self.confirm {
            return Err(AppError::invalid(
                "server.confirm_required",
                "Explicit confirmation is required",
            ));
        }
        Ok(create_arguments(
            json!({"@type": self.action.native_type()}),
        ))
    }

    /// Called only after transport has correlated the method name and call identifier.
    pub(crate) fn project_native(&self, response: &Value) -> AppResult<ServerActionResult> {
        let created = created_operation(response)?;
        let id = created
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        if !native_id(id) {
            return Err(malformed());
        }
        Ok(ServerActionResult {
            action: self.action,
            acknowledged: true,
        })
    }
}

fn create_arguments(operation: Value) -> Value {
    Value::Object(serde_json::Map::from_iter([(
        "create".into(),
        Value::Object(serde_json::Map::from_iter([(
            CREATION_ID.into(),
            operation,
        )])),
    )]))
}

/// Computed actions acknowledge with a result object, not an object identifier.
/// Do not run ordinary registry create-id validation on diagnostic results.
fn created_operation(response: &Value) -> AppResult<&Value> {
    if !response.is_object() {
        return Err(malformed());
    }
    for field in ["notCreated", "notUpdated", "notDestroyed"] {
        if let Some(errors) = response.get(field).filter(|v| !v.is_null()) {
            let errors = errors.as_object().ok_or_else(malformed)?;
            if !errors.is_empty() {
                return Err(AppError::conflict(
                    "stalwart.rejected",
                    "Stalwart rejected the operation",
                ));
            }
        }
    }
    for field in ["updated", "destroyed"] {
        if let Some(value) = response.get(field).filter(|v| !v.is_null()) {
            let empty = match field {
                "updated" => value.as_object().is_some_and(serde_json::Map::is_empty),
                _ => value.as_array().is_some_and(Vec::is_empty),
            };
            if !empty {
                return Err(malformed());
            }
        }
    }
    let created = response
        .get("created")
        .and_then(Value::as_object)
        .ok_or_else(malformed)?;
    if created.len() != 1 {
        return Err(malformed());
    }
    created
        .get(CREATION_ID)
        .filter(|v| v.is_object())
        .ok_or_else(malformed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DiagnosticFixture {
    SpamBasic,
    SpamGtube,
    DmarcBasic,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiagnosticsRequest {
    pub(crate) fixture: DiagnosticFixture,
    pub(crate) confirm: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SpamVerdict {
    Spam,
    Ham,
    Reject,
    Discard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum AuthResult {
    Pass,
    Fail,
    SoftFail,
    TempError,
    PermError,
    Neutral,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DmarcPolicy {
    None,
    Quarantine,
    Reject,
    Unspecified,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum DiagnosticsResult {
    Spam {
        fixture: DiagnosticFixture,
        score: f64,
        result: SpamVerdict,
        tag_count: usize,
        /// Scores only: tag names and native descriptions never leave the boundary.
        tag_scores: Vec<f64>,
    },
    Dmarc {
        fixture: DiagnosticFixture,
        spf_ehlo_result: AuthResult,
        spf_mail_from_result: AuthResult,
        ip_rev_result: AuthResult,
        dkim_results: Vec<AuthResult>,
        dkim_pass: bool,
        dkim2_result: AuthResult,
        dkim2_pass: bool,
        arc_result: AuthResult,
        dmarc_result: AuthResult,
        dmarc_pass: bool,
        dmarc_policy: DmarcPolicy,
        /// Native elapsed duration in milliseconds.
        elapsed: u64,
    },
}

impl DiagnosticsRequest {
    /// No user-provided message, address, domain, network target or authentication identity.
    pub(crate) fn native_arguments(&self) -> Value {
        let operation = match self.fixture {
            DiagnosticFixture::SpamBasic | DiagnosticFixture::SpamGtube => json!({
                "@type": "ClassifySpam",
                "message": if self.fixture == DiagnosticFixture::SpamGtube {
                    GTUBE_MESSAGE
                } else {
                    BASIC_MESSAGE
                },
                "remoteIp": "192.0.2.1",
                "ehloDomain": "example.com",
                "authenticatedAs": null,
                "isTls": false,
                "mailFrom": "sender@example.com",
                "mailFromParameters": null,
                "rcptTo": {"recipient@example.org": true}
            }),
            DiagnosticFixture::DmarcBasic => json!({
                "@type": "TroubleshootDmarc",
                "message": BASIC_MESSAGE,
                "remoteIp": "192.0.2.1",
                "ehloDomain": "example.com",
                "mailFrom": "sender@example.com",
                // Native validation requires these before computing and overwriting them.
                "spfEhloDomain": "example.com",
                "spfMailFromDomain": "example.com",
                "rcptTo": {"recipient@example.org": true}
            }),
        };
        create_arguments(operation)
    }

    /// Validate an explicit computed acknowledgement and project only safe scalar fields.
    pub(crate) fn project_native(&self, response: &Value) -> AppResult<DiagnosticsResult> {
        let value = created_operation(response)?;
        match self.fixture {
            DiagnosticFixture::SpamBasic | DiagnosticFixture::SpamGtube => {
                let tags = value
                    .get("tags")
                    .and_then(Value::as_object)
                    .ok_or_else(malformed)?;
                if tags.len() > 10_000 {
                    return Err(malformed());
                }
                let tag_scores = tags
                    .values()
                    .map(|tag| {
                        if !matches!(
                            tag.get("disposition").and_then(Value::as_str),
                            Some("score" | "reject" | "discard")
                        ) {
                            return Err(malformed());
                        }
                        finite_score(tag.get("score").ok_or_else(malformed)?)
                    })
                    .collect::<AppResult<Vec<_>>>()?;
                let result = match value.get("result").and_then(Value::as_str) {
                    Some("spam") => SpamVerdict::Spam,
                    Some("ham") => SpamVerdict::Ham,
                    Some("reject") => SpamVerdict::Reject,
                    Some("discard") => SpamVerdict::Discard,
                    _ => return Err(malformed()),
                };
                Ok(DiagnosticsResult::Spam {
                    fixture: self.fixture,
                    score: finite_score(value.get("score").ok_or_else(malformed)?)?,
                    result,
                    tag_count: tags.len(),
                    tag_scores,
                })
            }
            DiagnosticFixture::DmarcBasic => {
                let dkim = value
                    .get("dkimResults")
                    .and_then(Value::as_object)
                    .ok_or_else(malformed)?;
                if dkim.len() > 100 {
                    return Err(malformed());
                }
                let dmarc_policy = match value.get("dmarcPolicy").and_then(Value::as_str) {
                    Some("none") => DmarcPolicy::None,
                    Some("quarantine") => DmarcPolicy::Quarantine,
                    Some("reject") => DmarcPolicy::Reject,
                    Some("unspecified") => DmarcPolicy::Unspecified,
                    _ => return Err(malformed()),
                };
                let elapsed = value
                    .get("elapsed")
                    .and_then(Value::as_u64)
                    .filter(|v| *v <= MAX_SAFE_INTEGER)
                    .ok_or_else(malformed)?;
                Ok(DiagnosticsResult::Dmarc {
                    fixture: self.fixture,
                    spf_ehlo_result: auth_field(value, "spfEhloResult")?,
                    spf_mail_from_result: auth_field(value, "spfMailFromResult")?,
                    ip_rev_result: auth_field(value, "ipRevResult")?,
                    dkim_results: dkim
                        .values()
                        .map(auth_result)
                        .collect::<AppResult<Vec<_>>>()?,
                    dkim_pass: boolean(value, "dkimPass")?,
                    dkim2_result: auth_field(value, "dkim2Result")?,
                    dkim2_pass: boolean(value, "dkim2Pass")?,
                    arc_result: auth_field(value, "arcResult")?,
                    dmarc_result: auth_field(value, "dmarcResult")?,
                    dmarc_pass: boolean(value, "dmarcPass")?,
                    dmarc_policy,
                    elapsed,
                })
            }
        }
    }
}

fn finite_score(value: &Value) -> AppResult<f64> {
    value
        .as_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(malformed)
}

fn boolean(value: &Value, field: &str) -> AppResult<bool> {
    value
        .get(field)
        .and_then(Value::as_bool)
        .ok_or_else(malformed)
}

fn auth_field(value: &Value, field: &str) -> AppResult<AuthResult> {
    auth_result(value.get(field).ok_or_else(malformed)?)
}

fn auth_result(value: &Value) -> AppResult<AuthResult> {
    match value.get("@type").and_then(Value::as_str) {
        Some("Pass") => Ok(AuthResult::Pass),
        Some("Fail") => Ok(AuthResult::Fail),
        Some("SoftFail") => Ok(AuthResult::SoftFail),
        Some("TempError") => Ok(AuthResult::TempError),
        Some("PermError") => Ok(AuthResult::PermError),
        Some("Neutral") => Ok(AuthResult::Neutral),
        Some("None") => Ok(AuthResult::None),
        _ => Err(malformed()),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub(crate) struct LogsRequest {
    /// Page size, from 1 through 100.
    #[serde(default = "default_log_limit")]
    pub(crate) limit: u32,
    /// Last native log identifier of the previous page; not a numeric offset.
    #[serde(default)]
    pub(crate) cursor: Option<String>,
    /// Allowlisted native event selector applied before pagination.
    #[serde(default)]
    pub(crate) event: Option<LogEvent>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LogEvent {
    Auth,
    Security,
    Delivery,
    Smtp,
    Imap,
    Http,
    Pop3,
    Managesieve,
    Jmap,
    MessageIngest,
    Spam,
    Queue,
    MessageIngestSpam,
    MessageIngestHam,
    SmtpDkimFail,
    SmtpDkim2Fail,
    SmtpDmarcFail,
    SmtpSpfEhloFail,
    SmtpSpfFromFail,
    SmtpIprevFail,
    SpamClassify,
    SpamDnsblError,
    SpamPyzorError,
}

impl LogEvent {
    /// Exact native `event` filter value. A native filter matches the exact event or its
    /// dotted descendants, so a category value also selects every event in that category.
    /// Selecting sibling events (for example DKIM and DKIM2 failures) needs separate
    /// requests because the native filter supports AND only.
    fn native_selector(self) -> &'static str {
        match self {
            Self::Auth => "auth",
            Self::Security => "security",
            Self::Delivery => "delivery",
            Self::Smtp => "smtp",
            Self::Imap => "imap",
            Self::Http => "http",
            Self::Pop3 => "pop3",
            Self::Managesieve => "manage-sieve",
            Self::Jmap => "jmap",
            Self::MessageIngest => "message-ingest",
            Self::Spam => "spam",
            Self::Queue => "queue",
            Self::MessageIngestSpam => "message-ingest.spam",
            Self::MessageIngestHam => "message-ingest.ham",
            Self::SmtpDkimFail => "smtp.dkim-fail",
            Self::SmtpDkim2Fail => "smtp.dkim2-fail",
            Self::SmtpDmarcFail => "smtp.dmarc-fail",
            Self::SmtpSpfEhloFail => "smtp.spf-ehlo-fail",
            Self::SmtpSpfFromFail => "smtp.spf-from-fail",
            Self::SmtpIprevFail => "smtp.iprev-fail",
            Self::SpamClassify => "spam.classify",
            Self::SpamDnsblError => "spam.dnsbl-error",
            Self::SpamPyzorError => "spam.pyzor-error",
        }
    }

    fn matches(self, event: &str) -> bool {
        let selector = self.native_selector();
        native_event_category(event)
            .is_some_and(|category| selector == event || selector == category)
    }
}

fn default_log_limit() -> u32 {
    50
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub(crate) struct LogEntry {
    pub(crate) id: String,
    pub(crate) timestamp: String,
    pub(crate) level: LogLevel,
    pub(crate) code: String,
    pub(crate) category: String,
    pub(crate) details: Vec<LogDetail>,
    pub(crate) details_omitted: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub(crate) struct LogDetail {
    pub(crate) key: String,
    pub(crate) value: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub(crate) struct LogsResult {
    pub(crate) available: bool,
    /// Native zero anchors restart enumeration; a full page ending at zero cannot continue safely.
    pub(crate) pagination_limited: bool,
    pub(crate) entries: Vec<LogEntry>,
    pub(crate) next_cursor: Option<String>,
}

impl LogsRequest {
    pub(crate) fn native_arguments(&self) -> AppResult<Value> {
        if !(1..=100).contains(&self.limit)
            || self
                .cursor
                .as_deref()
                .is_some_and(|v| v == "a" || !native_id(v))
        {
            return Err(AppError::invalid(
                "server.invalid_logs",
                "Invalid log page request",
            ));
        }
        let mut arguments = json!({
            "limit": self.limit,
            "position": 0,
            "sort": [{"property": "id", "isAscending": false}]
        });
        if let Some(cursor) = &self.cursor {
            // Native logs skip the anchor themselves; anchorOffset must not skip another row.
            arguments["anchor"] = json!(cursor);
        }
        if let Some(event) = self.event {
            // Select before paging so a bounded page contains matching entries from history.
            arguments["filter"] = json!({"event": event.native_selector()});
        }
        Ok(arguments)
    }

    /// Validate `x:Log/query` before using its identifiers in `x:Log/get`.
    pub(crate) fn native_ids(&self, response: &Value) -> AppResult<Vec<String>> {
        self.native_arguments()?;
        if response.get("position").and_then(Value::as_u64) != Some(0) {
            return Err(malformed());
        }
        let ids = response
            .get("ids")
            .and_then(Value::as_array)
            .ok_or_else(malformed)?;
        if ids.len() > self.limit as usize {
            return Err(malformed());
        }
        let mut unique = HashSet::new();
        ids.iter()
            .map(|id| {
                let id = id
                    .as_str()
                    .filter(|id| native_id(id))
                    .ok_or_else(malformed)?;
                if self.cursor.as_deref() == Some(id) || !unique.insert(id) {
                    return Err(malformed());
                }
                Ok(id.to_owned())
            })
            .collect()
    }

    /// Request the bounded page's native details for defensive decoding.
    pub(crate) fn native_get_arguments(&self, ids: &[String]) -> AppResult<Value> {
        self.native_arguments()?;
        validate_ids(ids, self.limit as usize)?;
        Ok(json!({"ids": ids, "properties": ["id", "timestamp", "level", "event", "details"]}))
    }

    /// Validate membership and restore query order; native get groups entries by file.
    pub(crate) fn project_native(&self, ids: &[String], response: &Value) -> AppResult<LogsResult> {
        self.native_get_arguments(ids)?;
        if response
            .get("notFound")
            .and_then(Value::as_array)
            .is_none_or(|v| !v.is_empty())
        {
            return Err(malformed());
        }
        let list = response
            .get("list")
            .and_then(Value::as_array)
            .ok_or_else(malformed)?;
        if list.len() != ids.len() {
            return Err(malformed());
        }
        let mut entries = Vec::with_capacity(ids.len());
        let mut seen = HashSet::new();
        for value in list {
            let id = value
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(malformed)?;
            if !ids.iter().any(|requested| requested == id) || !seen.insert(id) {
                return Err(malformed());
            }
        }
        for id in ids {
            let value = list
                .iter()
                .find(|value| value.get("id").and_then(Value::as_str) == Some(id.as_str()))
                .ok_or_else(malformed)?;
            let entry = log_entry(id, value)?;
            if let Some(event) = self.event {
                // A native page outside the requested selector means the filter was not
                // applied; fail closed instead of returning a silently empty historical view.
                let native_event = value
                    .get("event")
                    .and_then(Value::as_str)
                    .ok_or_else(malformed)?;
                if !event.matches(native_event) {
                    return Err(malformed());
                }
            }
            entries.push(entry);
        }
        let full_page = ids.len() == self.limit as usize;
        let pagination_limited = full_page && ids.last().is_some_and(|id| id == "a");
        Ok(LogsResult {
            available: true,
            pagination_limited,
            entries,
            // A full page may be the last page; the next request can validly return no entries.
            next_cursor: if full_page && !pagination_limited {
                ids.last().cloned()
            } else {
                None
            },
        })
    }
}

fn validate_ids(ids: &[String], limit: usize) -> AppResult<()> {
    let unique: HashSet<_> = ids.iter().collect();
    if ids.len() > limit || unique.len() != ids.len() || ids.iter().any(|id| !native_id(id)) {
        return Err(malformed());
    }
    Ok(())
}

/// Canonical lower-case native base32 u64, rejecting overflow and leading-zero aliases.
pub(crate) fn native_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 13 || (id.len() > 1 && id.starts_with('a')) {
        return false;
    }
    let mut number = 0u64;
    for byte in id.bytes() {
        let Some(digit) = ID_ALPHABET.iter().position(|candidate| *candidate == byte) else {
            return false;
        };
        let Some(next) = number
            .checked_mul(32)
            .and_then(|n| n.checked_add(digit as u64))
        else {
            return false;
        };
        number = next;
    }
    number != u64::MAX
}

pub(super) fn native_event_category(event: &str) -> Option<&str> {
    let valid_part = |part: &str| {
        !part.is_empty()
            && part.len() <= 64
            && part.as_bytes()[0].is_ascii_lowercase()
            && part
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            && !part.ends_with('-')
            && !part.contains("--")
    };
    event
        .split_once('.')
        .filter(|(category, name)| valid_part(category) && valid_part(name))
        .map(|(category, _)| category)
}

fn log_entry(id: &str, value: &Value) -> AppResult<LogEntry> {
    let timestamp = value
        .get("timestamp")
        .and_then(Value::as_str)
        .ok_or_else(malformed)?;
    if timestamp.len() > 64 {
        return Err(malformed());
    }
    let timestamp = DateTime::parse_from_rfc3339(timestamp)
        .map_err(|_| malformed())?
        .with_timezone(&Utc)
        .to_rfc3339_opts(SecondsFormat::Secs, true);
    let level = match value.get("level").and_then(Value::as_str) {
        Some("error") => LogLevel::Error,
        Some("warn") => LogLevel::Warn,
        Some("info") => LogLevel::Info,
        Some("debug") => LogLevel::Debug,
        Some("trace") => LogLevel::Trace,
        _ => return Err(malformed()),
    };
    let event = value
        .get("event")
        .and_then(Value::as_str)
        .ok_or_else(malformed)?;
    let (code, category) =
        native_event_category(event).map_or(("unknown", "unknown"), |category| (event, category));
    let (details, details_omitted) = match value.get("details") {
        None | Some(Value::Null) => (Vec::new(), false),
        Some(Value::String(raw)) => super::log_details::decode(raw, native_event_category(event)),
        Some(_) => (Vec::new(), true),
    };
    Ok(LogEntry {
        id: id.to_owned(),
        timestamp,
        level,
        code: code.to_owned(),
        category: category.to_owned(),
        details,
        details_omitted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_zero_log_id_is_not_advertised_as_a_continuation() {
        let request = LogsRequest {
            limit: 1,
            cursor: None,
            event: None,
        };
        let result = request.project_native(&["a".into()], &json!({"list":[{"id":"a","timestamp":"2026-01-01T00:00:00Z","level":"info","event":"server.startup"}],"notFound":[]})).unwrap();
        assert!(
            result.next_cursor.is_none(),
            "native zero anchor restarts enumeration, rather than continuing"
        );
        assert!(result.pagination_limited);
        assert!(
            LogsRequest {
                limit: 1,
                cursor: Some("a".into()),
                event: None,
            }
            .native_arguments()
            .is_err()
        );
    }

    fn created(value: Value) -> Value {
        Value::Object(serde_json::Map::from_iter([(
            "created".into(),
            Value::Object(serde_json::Map::from_iter([(CREATION_ID.into(), value)])),
        )]))
    }

    fn spam() -> Value {
        json!({"score": 3.5, "result": "spam", "tags": {"PRIVATE_SENTINEL": {"score": 2.0, "disposition": "score"}}, "message": "PRIVATE_SENTINEL", "authenticatedAs": "PRIVATE_SENTINEL"})
    }

    fn dmarc() -> Value {
        json!({
            "spfEhloResult": {"@type": "SoftFail", "details": "PRIVATE_SENTINEL"},
            "spfMailFromResult": {"@type": "None"}, "ipRevResult": {"@type": "None"},
            "dkimResults": {"0": {"@type": "PermError", "details": "PRIVATE_SENTINEL"}},
            "dkimPass": false, "dkim2Result": {"@type": "None"}, "dkim2Pass": false,
            "arcResult": {"@type": "None"}, "dmarcResult": {"@type": "Fail", "details": "PRIVATE_SENTINEL"},
            "dmarcPass": false, "dmarcPolicy": "none", "elapsed": 0,
            "spfEhloDomain": "PRIVATE_SENTINEL", "ipRevPtr": {"PRIVATE_SENTINEL": true}
        })
    }

    #[test]
    fn actions_are_confirmed_fixed_create_only_operations() {
        let actions = [
            ServerAction::ReloadSettings,
            ServerAction::ReloadTlsCertificates,
            ServerAction::ReloadLookupStores,
            ServerAction::ReloadBlockedIps,
            ServerAction::InvalidateCaches,
            ServerAction::InvalidateNegativeCaches,
            ServerAction::PauseMtaQueue,
            ServerAction::ResumeMtaQueue,
        ];
        for action in actions {
            let request = ServerActionRequest {
                action,
                confirm: true,
            };
            assert_eq!(
                request.native_arguments().unwrap(),
                create_arguments(json!({"@type": action.native_type()}))
            );
            assert!(
                request
                    .project_native(&created(json!({"id": "b"})))
                    .unwrap()
                    .acknowledged
            );
            assert!(
                ServerActionRequest {
                    action,
                    confirm: false
                }
                .native_arguments()
                .is_err()
            );
            assert!(request.project_native(&created(json!({}))).is_err());
        }
        assert!(
            serde_json::from_value::<ServerActionRequest>(
                json!({"action":"update-apps", "confirm":true})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<ServerActionRequest>(
                json!({"action":"reload-settings", "confirm":true, "update":{}})
            )
            .is_err()
        );
    }

    #[test]
    fn diagnostic_inputs_are_fixed_and_reject_extra_fields() {
        for fixture in [
            DiagnosticFixture::SpamBasic,
            DiagnosticFixture::SpamGtube,
            DiagnosticFixture::DmarcBasic,
        ] {
            let request = DiagnosticsRequest {
                fixture,
                confirm: true,
            };
            let arguments = request.native_arguments();
            let operation = &arguments["create"][CREATION_ID];
            assert_eq!(operation["remoteIp"], "192.0.2.1");
            if fixture == DiagnosticFixture::DmarcBasic {
                // Native validation runs before computing and overwriting these output domains.
                assert_eq!(operation["spfEhloDomain"], "example.com");
                assert_eq!(operation["spfMailFromDomain"], "example.com");
            }
            let recipients = &operation["rcptTo"];
            assert_eq!(recipients, &json!({"recipient@example.org": true}));
            assert!(
                operation["message"]
                    .as_str()
                    .unwrap()
                    .contains("sender@example.com")
            );
            assert!(
                operation["message"]
                    .as_str()
                    .unwrap()
                    .contains("recipient@example.org")
            );
            assert_eq!(
                operation["message"]
                    .as_str()
                    .unwrap()
                    .contains("GTUBE-STANDARD"),
                fixture == DiagnosticFixture::SpamGtube
            );
            let mut input = json!({"fixture": fixture});
            input["message"] = json!("arbitrary message");
            assert!(serde_json::from_value::<DiagnosticsRequest>(input).is_err());
        }
        assert!(serde_json::from_value::<DiagnosticsRequest>(json!({"fixture":"custom"})).is_err());
    }

    #[test]
    fn computed_acknowledgements_need_no_id_and_strip_sensitive_fields() {
        for (fixture, value) in [
            (DiagnosticFixture::SpamBasic, spam()),
            (DiagnosticFixture::DmarcBasic, dmarc()),
        ] {
            let result = DiagnosticsRequest {
                fixture,
                confirm: true,
            }
            .project_native(&created(value))
            .unwrap();
            assert!(
                !serde_json::to_string(&result)
                    .unwrap()
                    .contains("PRIVATE_SENTINEL")
            );
        }
        let request = DiagnosticsRequest {
            fixture: DiagnosticFixture::DmarcBasic,
            confirm: true,
        };
        let mut unsigned = dmarc();
        unsigned["dkimResults"] = json!({});
        let result = request.project_native(&created(unsigned)).unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap()["dkim_results"],
            json!([])
        );
    }

    #[test]
    fn missing_conflicting_and_malformed_acknowledgements_fail_closed() {
        let request = DiagnosticsRequest {
            fixture: DiagnosticFixture::SpamBasic,
            confirm: true,
        };
        for response in [
            json!({}),
            json!({"created":{}}),
            json!({"created":{"other":spam()}}),
            json!({"created":{CREATION_ID:spam(), "extra":spam()}}),
            created(Value::Null),
            json!({"created":{CREATION_ID:spam()},"notCreated":{CREATION_ID:{"description":"PRIVATE_SENTINEL"}}}),
            json!({"created":{CREATION_ID:spam()},"updated":{"other":null}}),
        ] {
            let error = request.project_native(&response).unwrap_err();
            assert!(!format!("{error:?}").contains("PRIVATE_SENTINEL"));
        }
        for (field, value) in [
            ("score", Value::Null),
            ("result", json!("PRIVATE_SENTINEL")),
            ("tags", json!([])),
        ] {
            let mut response = spam();
            response[field] = value;
            assert!(request.project_native(&created(response)).is_err());
        }
        let request = DiagnosticsRequest {
            fixture: DiagnosticFixture::DmarcBasic,
            confirm: true,
        };
        for (field, value) in [
            ("elapsed", json!(-1)),
            ("elapsed", json!(MAX_SAFE_INTEGER + 1)),
            ("dkimPass", json!("false")),
            ("spfEhloResult", json!({"@type":"PRIVATE_SENTINEL"})),
            ("dmarcPolicy", json!("PRIVATE_SENTINEL")),
            ("dkimResults", json!([])),
        ] {
            let mut response = dmarc();
            response[field] = value;
            assert!(request.project_native(&created(response)).is_err());
        }
    }

    #[test]
    fn log_requests_are_bounded_and_use_native_anchors() {
        for limit in [0, 101, u32::MAX] {
            assert!(
                LogsRequest {
                    limit,
                    cursor: None,
                    event: None,
                }
                .native_arguments()
                .is_err()
            );
        }
        for cursor in [
            "",
            "aa",
            "A",
            "2/../../file",
            "3333333333333",
            "p333333333333",
            "b".repeat(14).as_str(),
        ] {
            assert!(
                LogsRequest {
                    limit: 1,
                    cursor: Some(cursor.into()),
                    event: None,
                }
                .native_arguments()
                .is_err()
            );
        }
        for limit in [1, 100] {
            let arguments = LogsRequest {
                limit,
                cursor: Some("b".into()),
                event: None,
            }
            .native_arguments()
            .unwrap();
            assert_eq!(arguments["anchor"], "b");
            assert_eq!(arguments["position"], 0);
            assert!(arguments.get("anchorOffset").is_none());
            assert!(arguments.get("filter").is_none());
        }
        assert!(serde_json::from_value::<LogsRequest>(json!({"limit":1,"text":"search"})).is_err());
    }

    #[test]
    fn allowlisted_event_filters_are_native_and_fail_closed() {
        for (event, selector, matching) in [
            ("auth", "auth", "auth.unknown-code"),
            ("security", "security", "security.unknown-code"),
            ("delivery", "delivery", "delivery.unknown-code"),
            ("smtp", "smtp", "smtp.dkim-fail"),
            ("imap", "imap", "imap.unknown-code"),
            ("http", "http", "http.unknown-code"),
            ("pop3", "pop3", "pop3.unknown-code"),
            ("managesieve", "manage-sieve", "manage-sieve.unknown-code"),
            ("jmap", "jmap", "jmap.unknown-code"),
            ("message-ingest", "message-ingest", "message-ingest.ham"),
            (
                "message-ingest-spam",
                "message-ingest.spam",
                "message-ingest.spam",
            ),
            (
                "message-ingest-ham",
                "message-ingest.ham",
                "message-ingest.ham",
            ),
            ("spam", "spam", "spam.unknown-code"),
            ("queue", "queue", "queue.unknown-code"),
            ("smtp-dkim-fail", "smtp.dkim-fail", "smtp.dkim-fail"),
            ("smtp-dkim2-fail", "smtp.dkim2-fail", "smtp.dkim2-fail"),
            ("smtp-dmarc-fail", "smtp.dmarc-fail", "smtp.dmarc-fail"),
            (
                "smtp-spf-ehlo-fail",
                "smtp.spf-ehlo-fail",
                "smtp.spf-ehlo-fail",
            ),
            (
                "smtp-spf-from-fail",
                "smtp.spf-from-fail",
                "smtp.spf-from-fail",
            ),
            ("smtp-iprev-fail", "smtp.iprev-fail", "smtp.iprev-fail"),
            ("spam-classify", "spam.classify", "spam.classify"),
            ("spam-dnsbl-error", "spam.dnsbl-error", "spam.dnsbl-error"),
            ("spam-pyzor-error", "spam.pyzor-error", "spam.pyzor-error"),
        ] {
            let request: LogsRequest =
                serde_json::from_value(json!({"event": event, "cursor": "b", "limit": 2})).unwrap();
            let arguments = request.native_arguments().unwrap();
            assert_eq!(arguments["filter"], json!({"event": selector}));
            assert_eq!(arguments["anchor"], "b");
            let result = request
                .project_native(
                    &["c".into()],
                    &json!({"list": [log("c", matching)], "notFound": []}),
                )
                .unwrap();
            assert_eq!(result.entries.len(), 1);
            assert_eq!(result.entries[0].code, matching);
            for other in [
                "server.startup",
                "auth.failed",
                "smtp.dkim2-fail",
                "smtp.dkim-fail.extra",
            ] {
                if request.event.unwrap().matches(other) {
                    continue;
                }
                assert!(
                    request
                        .project_native(
                            &["c".into()],
                            &json!({"list": [log("c", other)], "notFound": []})
                        )
                        .is_err(),
                    "{event} must reject readback event {other}"
                );
            }
        }
        for (event, other) in [
            ("message-ingest-spam", "message-ingest.ham"),
            ("message-ingest-ham", "message-ingest.spam"),
            ("smtp-dkim-fail", "smtp.dkim2-fail"),
            ("smtp-dkim2-fail", "smtp.dkim-fail"),
            ("smtp-dmarc-fail", "smtp.dkim-fail"),
            ("smtp-spf-from-fail", "smtp.spf-ehlo-fail"),
            ("spam-classify", "spam.dnsbl-error"),
            ("spam-dnsbl-error", "spam.pyzor-error"),
        ] {
            let request: LogsRequest =
                serde_json::from_value(json!({"event": event, "limit": 1})).unwrap();
            assert!(
                request
                    .project_native(
                        &["c".into()],
                        &json!({"list": [log("c", other)], "notFound": []})
                    )
                    .is_err()
            );
        }
        assert!(serde_json::from_value::<LogsRequest>(json!({"event":"arbitrary"})).is_err());
    }

    #[test]
    fn auth_opaque_details_are_not_disclosed() {
        let mut value = log("b", "auth.failed");
        value["details"] = json!(
            "accountName = \"user@example.com\", remoteIp = 192.0.2.1, details = \"OPAQUE_SENTINEL\", causedBy = failure (auth.error) { details = \"OPAQUE_SENTINEL\" }"
        );
        let entry = log_entry("b", &value).unwrap();
        assert!(
            !serde_json::to_string(&entry)
                .unwrap()
                .contains("OPAQUE_SENTINEL")
        );
        assert!(entry.details_omitted);
        assert_eq!(entry.details[0].value, "user@example.com");
    }

    #[test]
    fn native_auth_expiration_codes_are_preserved() {
        for code in ["auth.token-expired", "auth.credential-expired"] {
            assert_eq!(log_entry("b", &log("b", code)).unwrap().code, code);
        }
    }

    #[test]
    fn authentication_context_survives_nested_causes_and_invalid_roots() {
        for (event, details) in [
            (
                "auth.failed",
                "accountId = 42, reason = \"OPAQUE_SENTINEL\", result = \"OPAQUE_SENTINEL\", causedBy = failure (store.error) { details = \"OPAQUE_SENTINEL\", remoteIp = 192.0.2.1 }",
            ),
            (
                "store.error",
                "accountId = 42, causedBy = failure (auth.failed) { causedBy = failure (store.error) { details = \"OPAQUE_SENTINEL\", reason = \"OPAQUE_SENTINEL\", remoteIp = 192.0.2.1 } }",
            ),
            (
                "bad event",
                "accountId = 42, details = \"OPAQUE_SENTINEL\", reason = \"OPAQUE_SENTINEL\"",
            ),
        ] {
            let mut value = log("b", event);
            value["details"] = json!(details);
            let entry = log_entry("b", &value).unwrap();
            assert!(entry.details_omitted);
            assert!(
                !serde_json::to_string(&entry)
                    .unwrap()
                    .contains("OPAQUE_SENTINEL")
            );
            assert!(
                entry
                    .details
                    .iter()
                    .any(|detail| detail.key == "accountId" && detail.value == "42")
            );
        }
        for details in [
            "causedBy = expired (auth.token-expired)",
            "causedBy = expired (auth.credential-expired) { accountId = 42 }",
        ] {
            let mut value = log("b", "auth.failed");
            value["details"] = json!(details);
            let entry = log_entry("b", &value).unwrap();
            assert!(!entry.details_omitted);
            assert!(entry.details[0].value.starts_with("auth."));
        }
    }

    #[test]
    fn native_event_codes_are_validated() {
        for code in [
            "auth.failed",
            "security.authentication-ban",
            "message-ingest.imap-append",
            "delivery.rcpt-to-failed",
            "smtp.dkim2-fail",
            "queue.quota-exceeded",
            "spam.dnsbl-error",
        ] {
            let entry = log_entry("b", &log("b", code)).unwrap();
            assert_eq!(entry.code, code);
            assert_eq!(entry.category, code.split_once('.').unwrap().0);
            assert!(
                !serde_json::to_string(&entry)
                    .unwrap()
                    .contains("PRIVATE_SENTINEL")
            );
        }
        let entry = log_entry("b", &log("b", "auth.PRIVATE_SENTINEL")).unwrap();
        assert_eq!(entry.code, "unknown");
        assert!(
            !serde_json::to_string(&entry)
                .unwrap()
                .contains("PRIVATE_SENTINEL")
        );
        for invalid in [
            "auth.bad.name",
            "auth.bad text",
            "auth.-bad",
            "auth.bad--name",
            &format!("auth.{}", "a".repeat(65)),
        ] {
            assert_eq!(log_entry("b", &log("b", invalid)).unwrap().code, "unknown");
        }
        assert_eq!(
            log_entry("b", &log("b", "store.unexpected-error"))
                .unwrap()
                .category,
            "store"
        );
    }

    fn log(id: &str, event: &str) -> Value {
        json!({"id":id,"timestamp":"2026-01-01T01:00:00+01:00","level":"info","event":event,"details":"PRIVATE_SENTINEL"})
    }

    #[test]
    fn logs_preserve_query_order_and_request_details() {
        let request = LogsRequest {
            limit: 2,
            cursor: None,
            event: None,
        };
        let ids = request
            .native_ids(&json!({"position":0,"ids":["b","c"]}))
            .unwrap();
        let result = request.project_native(&ids, &json!({"list":[log("c","PRIVATE_SENTINEL"),log("b","server.startup")],"notFound":[]})).unwrap();
        assert_eq!(result.entries[0].id, "b");
        assert_eq!(result.entries[0].timestamp, "2026-01-01T00:00:00Z");
        assert_eq!(result.entries[0].category, "server");
        assert_eq!(result.entries[1].code, "unknown");
        assert_eq!(result.entries[1].category, "unknown");
        assert_eq!(result.next_cursor.as_deref(), Some("c"));
        assert!(
            !serde_json::to_string(&result)
                .unwrap()
                .contains("PRIVATE_SENTINEL")
        );
        assert_eq!(
            request.native_get_arguments(&ids).unwrap()["properties"],
            json!(["id", "timestamp", "level", "event", "details"])
        );
        assert!(
            request
                .project_native(&[], &json!({"list":[],"notFound":[]}))
                .unwrap()
                .next_cursor
                .is_none()
        );
    }

    #[test]
    fn log_projection_keeps_safe_details_and_accepts_missing_native_details() {
        let request = LogsRequest {
            limit: 2,
            cursor: None,
            event: None,
        };
        let ids = vec!["b".into(), "c".into()];
        let response = json!({"list": [
            {"id":"b", "timestamp":"2026-01-01T00:00:00Z", "level":"error", "event":"delivery.remote-error", "details":"accountName = \"user@example.com\", remoteIp = 192.0.2.1, queueId = 42, reason = \"connection failed\", contents = \"private body\""},
            {"id":"c", "timestamp":"2026-01-01T00:00:00Z", "level":"info", "event":"server.startup"}
        ], "notFound": []});
        let result = request.project_native(&ids, &response).unwrap();
        assert_eq!(result.entries[0].details.len(), 4);
        assert_eq!(result.entries[0].details[0].value, "user@example.com");
        assert!(result.entries[0].details_omitted);
        assert!(
            !serde_json::to_string(&result)
                .unwrap()
                .contains("private body")
        );
        assert!(result.entries[1].details.is_empty());
        assert!(!result.entries[1].details_omitted);
    }

    #[test]
    fn native_log_shapes_and_membership_are_validated() {
        let request = LogsRequest {
            limit: 1,
            cursor: Some("b".into()),
            event: None,
        };
        for response in [
            json!({"ids":["c"]}),
            json!({"position":1,"ids":["c"]}),
            json!({"position":0,"ids":["b"]}),
            json!({"position":0,"ids":["c","c"]}),
            json!({"position":0,"ids":["PRIVATE_SENTINEL"]}),
        ] {
            assert!(request.native_ids(&response).is_err());
        }
        let ids = vec!["c".into()];
        for response in [
            json!({"list":[log("c","server.startup")]}),
            json!({"list":[],"notFound":["c"]}),
            json!({"list":[log("d","server.startup")],"notFound":[]}),
        ] {
            assert!(request.project_native(&ids, &response).is_err());
        }
        for (field, value) in [
            ("timestamp", json!("PRIVATE_SENTINEL")),
            ("level", json!("PRIVATE_SENTINEL")),
            ("event", Value::Null),
        ] {
            let mut entry = log("c", "server.startup");
            entry[field] = value;
            assert!(
                request
                    .project_native(&ids, &json!({"list":[entry],"notFound":[]}))
                    .is_err()
            );
        }
    }
}
