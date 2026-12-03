//! Delivery rules of a mailbox: quarantine, forwarding and auto-reply.
//!
//! The rules are stored as the mailbox's own Sieve script. The first line of that script is a
//! marker, `# starmin-rules v1 <base64url(JSON of DeliveryRules)>`; the panel reads the model
//! back from the marker only, so a script a user edited by hand is never mistaken for a panel
//! one. The format is documented in `docs/sieve-format.md` so other tools can produce it.

use std::collections::BTreeSet;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::directory::validate_address;
use crate::error::{AppError, AppResult};

/// First bytes of a panel-managed script; the rest of the line is base64url-encoded JSON.
pub(crate) const MARKER_PREFIX: &str = "# starmin-rules v1 ";
/// Name of the Sieve script the panel owns inside the mailbox.
pub(crate) const SCRIPT_NAME: &str = "starmin";
/// At most this many forwarding targets, to bound the redirect fan-out.
pub(crate) const MAX_FORWARDS: usize = 10;
/// Bound the number of filename patterns evaluated for each MIME part.
pub(crate) const MAX_ATTACHMENT_EXTENSIONS: usize = 20;
/// Longest accepted sender address or domain and subject substring in a condition.
const MAX_CONDITION_TEXT: usize = 255;
/// `header`/`address` string comparisons are case-insensitive unless stated otherwise: the
/// default comparator is `i;ascii-casemap`, so conditions normalise to lower case and match
/// with `:is`/`:contains`, never with `:regex`.
const CASE_COMPARATOR: &str = "i;ascii-casemap";
/// Stalwart maps its own spam threshold to 50%; absent classification tests as zero.
const SPAM_TEST: &str = "spamtest :percent :value \"ge\" :comparator \"i;ascii-numeric\" \"50\"";
const SPAM_EXTENSIONS: [&str; 3] = ["comparator-i;ascii-numeric", "relational", "spamtestplus"];
const QUARANTINE_EXTENSIONS: [&str; 3] = ["fileinto", "mailbox", "special-use"];

/// Delivery rules of one mailbox.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub(crate) struct DeliveryRules {
    /// Deliver to the mailbox itself as well as forwarding.
    #[serde(default)]
    pub(crate) keep_copy: bool,
    /// Addresses the mail is redirected to.
    #[serde(default)]
    pub(crate) forward_to: Vec<String>,
    /// Quarantine matching filenames before forwarding or replying. Extensions have no dot.
    /// Enclosed messages are quarantined too, since MIME iteration does not inspect their body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) blocked_attachment_extensions: Vec<String>,
    /// Quarantine server-classified spam before delivery actions. Unclassified mail passes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) quarantine_spam: bool,
    /// An optional date window for redirects; outside it the mailbox keeps the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) forward_window: Option<ForwardWindow>,
    /// An optional condition on the incoming message; when present, forwarding, discard and
    /// auto-reply run only for messages it matches. Quarantine is unaffected and always first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) condition: Option<DeliveryCondition>,
    /// Auto-reply; absent means the mailbox does not auto-reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) auto_reply: Option<AutoReply>,
}

/// A finite, native-Sieve-executable condition on an incoming message.
///
/// Every present field must match (logical AND). At least one field is required. Matching uses
/// the default case-insensitive comparator over parsed header addresses; no regular expressions
/// and no substring aliases are implied.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub(crate) struct DeliveryCondition {
    /// Exact `From` address, compared case-insensitively against the parsed address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) from: Option<String>,
    /// `From` domain, compared case-insensitively against the parsed domain part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) from_domain: Option<String>,
    /// Case-insensitive substring of the `Subject` header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) subject_contains: Option<String>,
}

/// Inclusive calendar dates in a fixed UTC offset; at least one bound is required.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub(crate) struct ForwardWindow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) start_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) end_date: Option<String>,
    /// Fixed UTC offset. On API writes, omission uses the configured rules default;
    /// persisted markers without an offset mean UTC, independent of configuration.
    #[serde(default = "utc_offset_default")]
    pub(crate) utc_offset: String,
}

/// Automatic reply sent while the mailbox is unattended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub(crate) struct AutoReply {
    /// Reply subject; `{subject}` is replaced with the original subject.
    pub(crate) subject: String,
    /// Plain-text reply body.
    pub(crate) body: String,
    /// Reply `From`; the mailbox's own address when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) from: Option<String>,
    /// First day a reply is sent, inclusive, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) start_date: Option<String>,
    /// Last day a reply is sent, inclusive, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) end_date: Option<String>,
    /// Fixed UTC offset. On API writes, omission uses the configured rules default;
    /// persisted markers without an offset mean UTC, independent of configuration.
    #[serde(default = "utc_offset_default")]
    pub(crate) utc_offset: String,
    /// 0 replies to every message; otherwise at most one reply per N days.
    #[serde(default)]
    pub(crate) interval_days: u32,
    /// Addresses besides the mailbox's own that count as "to me".
    #[serde(default)]
    pub(crate) extra_addresses: Vec<String>,
}

fn utc_offset_default() -> String {
    "+0000".to_owned()
}

impl DeliveryRules {
    /// Resolve omitted request offsets before typed decoding. The marker decoder deliberately
    /// does not use deployment defaults: changing configuration must not move existing dates.
    pub(crate) fn from_request(
        mut value: serde_json::Value,
        default_offset: &str,
    ) -> AppResult<Self> {
        let invalid =
            || AppError::invalid("rules.invalid_request", "invalid delivery rules request");
        if !value.is_object() {
            return Err(invalid());
        }
        for field in ["forward_window", "auto_reply", "condition"] {
            match value.get_mut(field) {
                Some(serde_json::Value::Object(window)) => {
                    if field != "condition" {
                        window.entry("utc_offset").or_insert_with(|| {
                            serde_json::Value::String(default_offset.to_owned())
                        });
                    }
                }
                None | Some(serde_json::Value::Null) => {}
                // Serde also accepts structs as sequences; only the documented object form
                // can resolve omission by field name without silently restoring marker UTC.
                Some(_) => return Err(invalid()),
            }
        }
        serde_json::from_value(value).map_err(|_| invalid())
    }

    /// Check the rules and normalise their addresses and dates in place.
    ///
    /// `own` are the mailbox's own addresses (primary and aliases); a forward to one of them
    /// would loop, so it is rejected.
    pub(crate) fn validate(&mut self, own: &[String]) -> AppResult<()> {
        for address in own {
            validate_sieve_text(address)?;
        }
        let mut blocked = BTreeSet::new();
        for extension in &self.blocked_attachment_extensions {
            let extension = extension.trim().to_ascii_lowercase();
            if extension.is_empty()
                || extension.len() > 32
                || !extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
            {
                return Err(AppError::invalid(
                    "rules.attachment_extension",
                    "an attachment extension must contain 1 to 32 ASCII letters or digits, without a dot",
                ));
            }
            blocked.insert(extension);
        }
        if blocked.len() > MAX_ATTACHMENT_EXTENSIONS {
            return Err(AppError::invalid(
                "rules.too_many_attachment_extensions",
                format!("at most {MAX_ATTACHMENT_EXTENSIONS} attachment extensions are allowed"),
            ));
        }
        self.blocked_attachment_extensions = blocked.into_iter().collect();
        let mut forwards: Vec<String> = Vec::new();
        for address in &self.forward_to {
            let address = validate_sieve_address(address)?;
            if is_own(&address, own) {
                return Err(AppError::invalid(
                    "rules.forward_loop",
                    format!("{address} is an address of this mailbox and would loop"),
                ));
            }
            if !forwards.contains(&address) {
                forwards.push(address);
            }
        }
        if forwards.len() > MAX_FORWARDS {
            return Err(AppError::invalid(
                "rules.too_many_forwards",
                format!("at most {MAX_FORWARDS} forwarding addresses are allowed"),
            ));
        }
        self.forward_to = forwards;
        if let Some(window) = &mut self.forward_window {
            if self.forward_to.is_empty() {
                return Err(AppError::invalid(
                    "rules.forward_window_without_targets",
                    "forwarding dates require at least one forwarding address",
                ));
            }
            window.validate()?;
        }
        if let Some(condition) = &mut self.condition {
            condition.validate()?;
        }
        if let Some(reply) = &mut self.auto_reply {
            reply.validate(own)?;
        }
        Ok(())
    }

    /// The marker line for this model, deterministic for equal models.
    pub(crate) fn marker(&self) -> String {
        let json = serde_json::to_string(self).expect("delivery rules are serializable");
        format!("{MARKER_PREFIX}{}", URL_SAFE_NO_PAD.encode(json.as_bytes()))
    }

    /// Render the whole Sieve script: the marker line first, then the rules.
    ///
    /// `primary` is the mailbox's own address (the default reply `From`), `own` its full set of
    /// addresses for the vacation `:addresses` test. Call [`DeliveryRules::validate`] first.
    pub(crate) fn render(&self, primary: &str, own: &[String]) -> String {
        let mut extensions: BTreeSet<&str> = BTreeSet::new();
        let mut body: Vec<String> = Vec::new();
        self.spam_filter(&mut extensions, &mut body);
        self.attachment_filter(&mut extensions, &mut body);

        let condition = self
            .condition
            .as_ref()
            .and_then(DeliveryCondition::sieve_test);
        let outer = if condition.is_some() { "    " } else { "" };

        if self
            .auto_reply
            .as_ref()
            .is_some_and(|r| r.subject.contains("{subject}"))
        {
            extensions.insert("variables");
            // Declare in the outer scope: vacation runs after the header-test block.
            body.push("set \"subj\" \"\";".to_owned());
            body.push("if header :matches \"subject\" \"*\" {".to_owned());
            body.push("    set \"subj\" \"${1}\";".to_owned());
            body.push("}".to_owned());
        }

        // Forwarding, discard and auto-reply run only when the optional condition matches;
        // outside it the implicit keep delivers. Quarantine above is unaffected.
        let mut gated: Vec<String> = Vec::new();
        self.forward_actions(&mut extensions, &mut gated);
        if let Some(reply) = &self.auto_reply {
            Self::vacation_action(&mut extensions, &mut gated, reply, primary, own);
        }

        if let Some(test) = condition {
            if !gated.is_empty() {
                body.push(format!("if {test} {{"));
                body.extend(gated.iter().map(|line| indent_block(line, outer)));
                body.push("}".to_owned());
            }
        } else {
            body.extend(gated);
        }

        let mut lines = vec![self.marker()];
        if !extensions.is_empty() {
            let list = extensions
                .iter()
                .map(|e| format!("\"{e}\""))
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("require [{list}];"));
        }
        if !body.is_empty() {
            lines.push(String::new());
            lines.extend(body);
        }
        let mut script = lines.join("\n");
        script.push('\n');
        script
    }

    /// Append the discard/forward statements and register the extensions they need.
    ///
    /// A plain redirect cancels the implicit keep only when it executes; an unexecuted
    /// redirect (outside its date window, or outside the condition) leaves the keep in place.
    fn forward_actions(&self, extensions: &mut BTreeSet<&str>, out: &mut Vec<String>) {
        if self.forward_to.is_empty() {
            if !self.keep_copy {
                out.push("discard;".to_owned());
            }
            return;
        }
        if self.keep_copy {
            extensions.insert("copy");
        }
        let windowed = self.forward_window.is_some();
        if let Some(window) = &self.forward_window {
            extensions.insert("date");
            extensions.insert("relational");
            let dates = date_conditions(
                window.start_date.as_deref(),
                window.end_date.as_deref(),
                &window.utc_offset,
            );
            out.push(format!("if allof ({}) {{", dates.join(", ")));
        }
        let indent = if windowed { "    " } else { "" };
        let copy = if self.keep_copy { " :copy" } else { "" };
        for address in &self.forward_to {
            out.push(format!("{indent}redirect{copy} {};", quote(address)));
        }
        if windowed {
            out.push("}".to_owned());
        }
    }

    /// Append the auto-reply statement, guarded by the native spam test, and register its
    /// extensions. Server-classified spam is never answered; supplied headers are ignored.
    fn vacation_action(
        extensions: &mut BTreeSet<&str>,
        out: &mut Vec<String>,
        reply: &AutoReply,
        primary: &str,
        own: &[String],
    ) {
        extensions.insert("vacation");
        if reply.interval_days == 0 {
            extensions.insert("vacation-seconds");
        }
        let dates = date_conditions(
            reply.start_date.as_deref(),
            reply.end_date.as_deref(),
            &reply.utc_offset,
        );
        if !dates.is_empty() {
            extensions.insert("date");
            extensions.insert("relational");
        }
        extensions.extend(SPAM_EXTENSIONS);
        let spam = format!("not {SPAM_TEST}");
        if dates.is_empty() {
            out.push(format!("if {spam} {{"));
        } else {
            out.push("if allof (".to_owned());
            out.push(format!("    {spam},"));
            for (i, date) in dates.iter().enumerate() {
                let end = if i + 1 == dates.len() { ") {" } else { "," };
                out.push(format!("    {date}{end}"));
            }
        }
        out.push(format!("    {}", reply.vacation_line(primary, own)));
        out.push("}".to_owned());
    }

    fn spam_filter(&self, extensions: &mut BTreeSet<&str>, body: &mut Vec<String>) {
        if !self.quarantine_spam {
            return;
        }
        extensions.extend(SPAM_EXTENSIONS);
        extensions.extend(QUARANTINE_EXTENSIONS);
        body.push(format!("if {SPAM_TEST} {{"));
        body.extend(quarantine_actions("    "));
        body.push("}".to_owned());
    }

    fn attachment_filter(&self, extensions: &mut BTreeSet<&str>, body: &mut Vec<String>) {
        if self.blocked_attachment_extensions.is_empty() {
            return;
        }
        extensions.extend(QUARANTINE_EXTENSIONS);
        extensions.extend(["foreverypart", "mime"]);
        let patterns = self
            .blocked_attachment_extensions
            .iter()
            .map(|extension| quote(&format!("*.{extension}")))
            .collect::<Vec<_>>()
            .join(", ");
        body.extend([
            "foreverypart {".to_owned(),
            "    if anyof (".to_owned(),
            format!("        header :mime :param \"filename\" :matches \"Content-Disposition\" [{patterns}],"),
            format!("        header :mime :param \"name\" :matches \"Content-Type\" [{patterns}],"),
            // Fail closed for enclosed messages; foreverypart only visits the outer message.
            "        header :mime :contenttype \"Content-Type\" [\"message/rfc822\", \"message/global\"]".to_owned(),
            "    ) {".to_owned(),
        ]);
        body.extend(quarantine_actions("        "));
        body.extend(["    }".to_owned(), "}".to_owned()]);
    }
}

fn quarantine_actions(indent: &str) -> [String; 2] {
    [
        format!("{indent}fileinto :create :specialuse \"\\\\Junk\" \"Junk Mail\";"),
        format!("{indent}stop;"),
    ]
}

impl AutoReply {
    fn validate(&mut self, own: &[String]) -> AppResult<()> {
        for text in [&self.subject, &self.body] {
            validate_sieve_text(text)?;
        }
        if let Some(from) = &self.from {
            self.from = Some(validate_sieve_address(from)?);
        }
        validate_dates(
            &mut self.start_date,
            &mut self.end_date,
            "validation.auto_reply_date",
        )?;
        validate_offset(&self.utc_offset)?;
        let mut extras: Vec<String> = Vec::new();
        for address in &self.extra_addresses {
            let address = validate_sieve_address(address)?;
            if !is_own(&address, own) && !extras.contains(&address) {
                extras.push(address);
            }
        }
        self.extra_addresses = extras;
        Ok(())
    }

    fn vacation_line(&self, primary: &str, own: &[String]) -> String {
        let from = self.from.clone().unwrap_or_else(|| primary.to_owned());
        let mut addresses: Vec<String> = own.to_vec();
        for extra in &self.extra_addresses {
            if !addresses.iter().any(|a| a.eq_ignore_ascii_case(extra)) {
                addresses.push(extra.clone());
            }
        }
        let list = addresses
            .iter()
            .map(|a| quote(a))
            .collect::<Vec<_>>()
            .join(", ");
        let interval = if self.interval_days == 0 {
            ":seconds 0".to_owned()
        } else {
            format!(":days {}", self.interval_days)
        };
        format!(
            "vacation {interval} :subject {} :from {} :addresses [{}] {};",
            self.sieve_subject(),
            quote(&from),
            list,
            quote(&self.body),
        )
    }

    fn sieve_subject(&self) -> String {
        quote(&self.subject).replace("{subject}", "${subj}")
    }
}

impl ForwardWindow {
    fn validate(&mut self) -> AppResult<()> {
        if self.start_date.is_none() && self.end_date.is_none() {
            return Err(AppError::invalid(
                "validation.forward_window_date",
                "forwarding requires a start or end date",
            ));
        }
        validate_dates(
            &mut self.start_date,
            &mut self.end_date,
            "validation.forward_window_date",
        )?;
        validate_offset(&self.utc_offset)
    }
}

impl DeliveryCondition {
    /// Check and normalise the condition in place. At least one field is required.
    fn validate(&mut self) -> AppResult<()> {
        normalize_condition_text(&mut self.from, "rules.condition_from")?;
        normalize_condition_text(&mut self.from_domain, "rules.condition_domain")?;
        normalize_condition_text(&mut self.subject_contains, "rules.condition_subject")?;
        if let Some(domain) = &self.from_domain
            && !domain.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label.chars().all(|c| c.is_alphanumeric() || c == '-')
            })
        {
            return Err(AppError::invalid(
                "rules.condition_domain",
                "the sender domain must contain valid domain labels, without wildcards or an address",
            ));
        }
        if let Some(from) = &self.from {
            // Reuse the address validator so a condition address has the same shape as a
            // forwarding target; the mailbox's own address is a valid From.
            let _ = validate_sieve_address(from)?;
        }
        if self.from.is_none() && self.from_domain.is_none() && self.subject_contains.is_none() {
            return Err(AppError::invalid(
                "rules.condition_empty",
                "a delivery condition needs a sender address, a sender domain or a subject",
            ));
        }
        Ok(())
    }

    /// The Sieve test expression matching this condition, or `None` when it has no fields.
    ///
    /// Uses `address :is` with the default `i;ascii-casemap` comparator for the sender and
    /// `header :contains` for the subject; values are already normalised and quoted.
    fn sieve_test(&self) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        if let Some(from) = &self.from {
            parts.push(format!(
                "address :all :is :comparator {} \"from\" {}",
                quote(CASE_COMPARATOR),
                quote(from)
            ));
        }
        if let Some(domain) = &self.from_domain {
            parts.push(format!(
                "address :domain :is :comparator {} \"from\" {}",
                quote(CASE_COMPARATOR),
                quote(domain)
            ));
        }
        if let Some(subject) = &self.subject_contains {
            parts.push(format!(
                "header :contains :comparator {} \"subject\" {}",
                quote(CASE_COMPARATOR),
                quote(subject)
            ));
        }
        match parts.len() {
            0 => None,
            1 => parts.pop(),
            _ => Some(format!("allof ({})", parts.join(", "))),
        }
    }
}

/// Trim and lower-case a condition string; reject empty or over-long values.
fn normalize_condition_text(value: &mut Option<String>, error_code: &'static str) -> AppResult<()> {
    let Some(text) = value.as_mut() else {
        return Ok(());
    };
    validate_sieve_text(text)?;
    let text = text.trim().to_lowercase();
    if text.is_empty() || text.chars().count() > MAX_CONDITION_TEXT {
        return Err(AppError::invalid(
            error_code,
            format!("a delivery condition value must contain 1 to {MAX_CONDITION_TEXT} characters"),
        ));
    }
    *value = Some(text);
    Ok(())
}

/// Read the model back from a script's marker line; `None` when the script is not a
/// panel-managed one or its marker is unreadable.
pub(crate) fn decode_marker(script: &str) -> Option<DeliveryRules> {
    let encoded = script.lines().next()?.strip_prefix(MARKER_PREFIX)?;
    let bytes = URL_SAFE_NO_PAD.decode(encoded.trim()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn is_own(address: &str, own: &[String]) -> bool {
    own.iter().any(|o| o.eq_ignore_ascii_case(address))
}

fn parse_date(value: &str, error_code: &'static str) -> AppResult<String> {
    NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
        .map(|d| d.format("%Y-%m-%d").to_string())
        .map_err(|_| {
            AppError::invalid(
                error_code,
                format!("invalid date {value:?}, expected YYYY-MM-DD"),
            )
        })
}

fn validate_dates(
    start: &mut Option<String>,
    end: &mut Option<String>,
    error_code: &'static str,
) -> AppResult<()> {
    *start = start
        .as_deref()
        .map(|s| parse_date(s, error_code))
        .transpose()?;
    *end = end
        .as_deref()
        .map(|s| parse_date(s, error_code))
        .transpose()?;
    if let (Some(first), Some(last)) = (&start, &end)
        && first > last
    {
        return Err(AppError::invalid(
            error_code,
            "the start date is after the end date",
        ));
    }
    Ok(())
}

fn date_conditions(start: Option<&str>, end: Option<&str>, offset: &str) -> Vec<String> {
    let zone = quote(offset);
    let mut out = Vec::new();
    if let Some(start) = start {
        out.push(format!(
            "currentdate :zone {zone} :value \"ge\" \"date\" {}",
            quote(start)
        ));
    }
    if let Some(end) = end {
        out.push(format!(
            "currentdate :zone {zone} :value \"le\" \"date\" {}",
            quote(end)
        ));
    }
    out
}

pub(crate) fn validate_offset(value: &str) -> AppResult<()> {
    let bytes = value.as_bytes();
    let ok = bytes.len() == 5
        && matches!(bytes[0], b'+' | b'-')
        && bytes[1..].iter().all(u8::is_ascii_digit)
        && (bytes[1] - b'0') * 10 + bytes[2] - b'0' <= 23
        && (bytes[3] - b'0') * 10 + bytes[4] - b'0' <= 59;
    if ok {
        Ok(())
    } else {
        Err(AppError::invalid(
            "validation.utc_offset",
            format!("invalid UTC offset {value:?}, expected +HHMM or -HHMM"),
        ))
    }
}

/// User-provided strings stay literal even when auto-reply enables Sieve variables globally.
fn validate_sieve_text(value: &str) -> AppResult<()> {
    if value.contains("${") {
        Err(AppError::invalid(
            "validation.sieve_text",
            "the text must not contain \"${\"",
        ))
    } else {
        Ok(())
    }
}

fn validate_sieve_address(value: &str) -> AppResult<String> {
    validate_sieve_text(value)?;
    validate_address(value)
}

/// Quote a Sieve string: `"` and `\` are escaped, everything else is kept.
fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        if matches!(c, '\\' | '"') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// Prefix every line of `block` with `indent`, keeping blank lines blank.
fn indent_block(block: &str, indent: &str) -> String {
    if indent.is_empty() {
        return block.to_owned();
    }
    block
        .lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{indent}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dated_request() -> serde_json::Value {
        serde_json::json!({
            "keep_copy": true,
            "forward_to": ["person@example.org"],
            "forward_window": { "start_date": "2026-10-05", "end_date": "2026-10-05" },
            "auto_reply": { "subject": "Away", "body": "Back soon", "start_date": "2026-10-05" }
        })
    }

    #[test]
    fn sequence_shaped_requests_cannot_bypass_configured_offsets() {
        let mut forward = dated_request();
        forward["forward_window"] = serde_json::json!(["2026-10-05", "2026-10-06"]);
        let mut reply = dated_request();
        reply["auto_reply"] = serde_json::json!(["Away", "Back soon"]);
        let mut condition = dated_request();
        condition["condition"] = serde_json::json!(["sender@example.org", null, null]);
        for body in [
            forward,
            reply,
            condition,
            serde_json::json!([true, ["person@example.org"]]),
        ] {
            let error = DeliveryRules::from_request(body, "+0300").expect_err(
                "requests must use the documented object shape, not Serde's sequence representation",
            );
            assert_eq!(error.code(), "rules.invalid_request");
        }
    }

    #[test]
    fn request_shape_checks_preserve_absent_and_null_optional_rules() {
        for offset in ["+0300", "-0530"] {
            for body in [
                serde_json::json!({}),
                serde_json::json!({"forward_window": null, "auto_reply": null, "condition": null}),
            ] {
                assert_eq!(
                    DeliveryRules::from_request(body, offset).unwrap(),
                    DeliveryRules::default()
                );
            }
        }
    }

    #[test]
    fn omitted_request_offsets_use_one_configured_default_and_round_trip_explicitly() {
        for offset in ["+0300", "-0530"] {
            let mut rules = DeliveryRules::from_request(dated_request(), offset).unwrap();
            rules.validate(&own()).unwrap();
            assert_eq!(rules.forward_window.as_ref().unwrap().utc_offset, offset);
            assert_eq!(rules.auto_reply.as_ref().unwrap().utc_offset, offset);
            let script = rules.render("me@example.com", &own());
            assert!(script.contains(&format!("currentdate :zone \"{offset}\"")));
            assert_eq!(decode_marker(&script), Some(rules));
        }
    }

    #[test]
    fn explicit_request_offsets_survive_changed_defaults_and_unrelated_edits() {
        let mut body = dated_request();
        body["forward_window"]["utc_offset"] = serde_json::json!("+0000");
        body["auto_reply"]["utc_offset"] = serde_json::json!("-0530");
        let mut rules = DeliveryRules::from_request(body, "+0300").unwrap();
        rules.validate(&own()).unwrap();
        let stored = decode_marker(&rules.render("me@example.com", &own())).unwrap();
        let mut edited = serde_json::to_value(stored).unwrap();
        edited["quarantine_spam"] = serde_json::json!(true);
        let edited = DeliveryRules::from_request(edited, "+0400").unwrap();
        assert_eq!(edited.forward_window.as_ref().unwrap().utc_offset, "+0000");
        assert_eq!(edited.auto_reply.as_ref().unwrap().utc_offset, "-0530");
        assert_eq!(
            edited.forward_window.unwrap().end_date.as_deref(),
            Some("2026-10-05")
        );
    }

    #[test]
    fn marker_omission_means_utc_not_the_deployment_default() {
        let marker = format!(
            "{MARKER_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(dated_request().to_string())
        );
        let rules = decode_marker(&marker).unwrap();
        assert_eq!(rules.forward_window.unwrap().utc_offset, "+0000");
        assert_eq!(rules.auto_reply.unwrap().utc_offset, "+0000");
    }

    #[test]
    fn explicit_invalid_request_offsets_are_not_replaced_with_the_default() {
        for field in ["forward_window", "auto_reply"] {
            for offset in [
                serde_json::Value::Null,
                serde_json::json!(42),
                serde_json::json!(""),
            ] {
                let mut body = dated_request();
                body[field]["utc_offset"] = offset;
                let result = DeliveryRules::from_request(body, "+0300")
                    .and_then(|mut rules| rules.validate(&own()));
                assert!(result.is_err());
            }
        }
    }

    fn reply(subject: &str, body: &str, interval_days: u32) -> AutoReply {
        AutoReply {
            subject: subject.to_owned(),
            body: body.to_owned(),
            from: None,
            start_date: None,
            end_date: None,
            utc_offset: "+0000".to_owned(),
            interval_days,
            extra_addresses: Vec::new(),
        }
    }

    fn rules(keep_copy: bool, forward_to: &[&str], auto_reply: Option<AutoReply>) -> DeliveryRules {
        DeliveryRules {
            keep_copy,
            forward_to: forward_to.iter().map(|a| (*a).to_owned()).collect(),
            forward_window: None,
            condition: None,
            auto_reply,
            blocked_attachment_extensions: Vec::new(),
            quarantine_spam: false,
        }
    }

    fn own() -> Vec<String> {
        vec!["me@example.com".to_owned()]
    }

    fn rendered(rules: &mut DeliveryRules) -> String {
        rules.validate(&own()).unwrap();
        rules.render("me@example.com", &own())
    }

    #[test]
    fn keep_and_forward_redirects_with_copy() {
        let mut r = rules(true, &["boss@example.org"], None);
        let script = rendered(&mut r);
        assert!(
            script.contains("redirect :copy \"boss@example.org\";"),
            "{script}"
        );
        assert!(script.contains("require [\"copy\"];"), "{script}");
    }

    #[test]
    fn attachment_filter_is_disabled_when_the_model_omits_extensions() {
        let mut r: DeliveryRules =
            serde_json::from_str(r#"{"keep_copy":true,"forward_to":[]}"#).unwrap();
        assert_eq!(r.blocked_attachment_extensions.len(), 0);
        let script = rendered(&mut r);
        assert!(!script.contains("foreverypart"));
        assert!(!script.contains("fileinto"));
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn spam_quarantine_is_disabled_and_omitted_by_default() {
        let mut r: DeliveryRules =
            serde_json::from_str(r#"{"keep_copy":true,"forward_to":[]}"#).unwrap();
        assert!(!r.quarantine_spam);
        let script = rendered(&mut r);
        assert!(!script.contains("spamtest"));
        assert!(!script.contains("fileinto"));
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            serde_json::json!({ "keep_copy": true, "forward_to": [] })
        );
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn spam_quarantine_round_trips_and_can_be_disabled() {
        let mut r = rules(true, &[], None);
        r.quarantine_spam = true;
        let script = rendered(&mut r);
        assert_eq!(decode_marker(&script), Some(r.clone()));
        assert!(script.contains(SPAM_TEST));
        r.quarantine_spam = false;
        assert!(!rendered(&mut r).contains("spamtest"));
    }

    #[test]
    fn spam_quarantine_precedes_every_delivery_action_and_date_window() {
        for keep_copy in [false, true] {
            for forwards in [vec![], vec!["boss@example.org"]] {
                for windowed in [false, true] {
                    if windowed && forwards.is_empty() {
                        continue;
                    }
                    let mut r = rules(keep_copy, &forwards, Some(reply("Re: {subject}", "Hi", 0)));
                    r.quarantine_spam = true;
                    if windowed {
                        r.forward_window = Some(ForwardWindow {
                            start_date: Some("2026-10-01".to_owned()),
                            end_date: None,
                            utc_offset: "+0000".to_owned(),
                        });
                    }
                    let script = rendered(&mut r);
                    let requires = script.lines().nth(1).unwrap();
                    for extension in SPAM_EXTENSIONS.into_iter().chain(QUARANTINE_EXTENSIONS) {
                        assert!(requires.contains(&quote(extension)), "{script}");
                    }
                    let quarantine = script.find(&format!("if {SPAM_TEST} {{")).unwrap();
                    let filed = script.find("fileinto :create :specialuse").unwrap();
                    let stop = script.find("stop;").unwrap();
                    assert!(quarantine < filed && filed < stop, "{script}");
                    for action in [
                        "currentdate",
                        "redirect ",
                        "discard;",
                        "vacation :",
                        "set \"subj\"",
                    ] {
                        if let Some(position) = script.find(action) {
                            assert!(stop < position, "{script}");
                        }
                    }
                    assert_eq!(decode_marker(&script), Some(r));
                }
            }
        }
    }

    #[test]
    fn spam_and_attachment_quarantine_use_independent_tests_and_one_destination() {
        let mut r = rules(false, &["boss@example.org"], None);
        r.quarantine_spam = true;
        r.blocked_attachment_extensions = vec!["exe".into()];
        let script = rendered(&mut r);
        assert!(script.contains(SPAM_TEST));
        assert!(script.contains("[\"*.exe\"]"));
        assert!(script.find("stop;").unwrap() < script.find("foreverypart {").unwrap());
        assert_eq!(script.matches("fileinto :create :specialuse").count(), 2);
        assert_eq!(script.matches("\\\\Junk\" \"Junk Mail\"").count(), 2);
        assert!(script.rfind("stop;").unwrap() < script.find("redirect ").unwrap());
        let requires = script.lines().nth(1).unwrap();
        for extension in SPAM_EXTENSIONS {
            assert_eq!(requires.matches(&quote(extension)).count(), 1, "{script}");
        }
    }

    #[test]
    fn attachment_extensions_are_normalised_sorted_and_deduplicated() {
        let mut r = rules(true, &[], None);
        r.blocked_attachment_extensions = vec![" EXE ".into(), "pdf".into(), "exe".into()];
        r.validate(&own()).unwrap();
        assert_eq!(r.blocked_attachment_extensions, ["exe", "pdf"]);
        let script = rendered(&mut r);
        assert!(script.contains("[\"*.exe\", \"*.pdf\"]"));
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn invalid_attachment_extensions_do_not_reach_the_renderer() {
        for extension in [
            "",
            ".exe",
            "*.exe",
            "tar.gz",
            "${name}",
            "exe;",
            "éxe",
            "exe/",
            "with space",
            &"x".repeat(33),
        ] {
            let mut r = rules(true, &[], None);
            r.blocked_attachment_extensions = vec![extension.to_owned()];
            assert_eq!(
                r.validate(&own()).unwrap_err().code(),
                "rules.attachment_extension"
            );
        }
        let mut r = rules(true, &[], None);
        r.blocked_attachment_extensions = (0..=MAX_ATTACHMENT_EXTENSIONS)
            .map(|n| format!("ext{n}"))
            .collect();
        assert_eq!(
            r.validate(&own()).unwrap_err().code(),
            "rules.too_many_attachment_extensions"
        );
    }

    #[test]
    fn attachment_quarantine_stops_before_every_delivery_and_reply_action() {
        for keep_copy in [true, false] {
            for forwards in [vec![], vec!["boss@example.org"]] {
                let mut r = rules(
                    keep_copy,
                    &forwards,
                    Some(reply("Away: {subject}", "Hi", 0)),
                );
                r.blocked_attachment_extensions = vec!["exe".into()];
                let script = rendered(&mut r);
                let requires = script.lines().nth(1).unwrap();
                for extension in ["fileinto", "foreverypart", "mailbox", "mime", "special-use"] {
                    assert!(requires.contains(&quote(extension)), "{script}");
                }
                assert!(
                    script.contains("fileinto :create :specialuse \"\\\\Junk\" \"Junk Mail\";")
                );
                assert!(script.contains("[\"message/rfc822\", \"message/global\"]"));
                let stop = script.find("stop;").unwrap();
                for action in ["redirect ", "discard;", "vacation :", "set \"subj\""] {
                    if let Some(position) = script.find(action) {
                        assert!(stop < position, "{script}");
                    }
                }
            }
        }
    }

    #[test]
    fn vacation_spam_guard_uses_server_classification_not_headers() {
        for windowed in [false, true] {
            let mut away = reply("Away", "Hi", 0);
            if windowed {
                away.start_date = Some("2026-10-01".to_owned());
            }
            let mut r = rules(true, &[], Some(away));
            let script = rendered(&mut r);
            assert!(
                script.contains(
                    "not spamtest :percent :value \"ge\" :comparator \"i;ascii-numeric\" \"50\""
                ),
                "vacation must use the server's classification: {script}"
            );
            assert!(!script.contains("X-Spam-"), "{script}");
        }
    }

    #[test]
    fn forward_only_redirects_without_copy() {
        let mut r = rules(false, &["boss@example.org"], None);
        let script = rendered(&mut r);
        assert!(
            script.contains("redirect \"boss@example.org\";"),
            "{script}"
        );
        assert!(!script.contains(":copy"), "{script}");
    }

    #[test]
    fn timed_forwarding_preserves_implicit_keep_outside_window() {
        let mut r = rules(false, &["boss@example.org"], None);
        r.forward_window = Some(ForwardWindow {
            start_date: Some("2026-10-01".to_owned()),
            end_date: Some("2026-10-31".to_owned()),
            utc_offset: "+0300".to_owned(),
        });
        let script = rendered(&mut r);
        assert!(
            script.contains("require [\"date\", \"relational\"]"),
            "{script}"
        );
        assert!(
            script.contains("if allof (currentdate :zone \"+0300\" :value \"ge\" \"date\" \"2026-10-01\", currentdate :zone \"+0300\" :value \"le\" \"date\" \"2026-10-31\") {\n    redirect \"boss@example.org\";\n}"),
            "{script}"
        );
        assert!(!script.contains("discard;"), "{script}");
        assert!(!script.contains(":copy"), "{script}");
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn timed_forwarding_with_copy_keeps_mail_and_reply_independent() {
        let mut r = rules(true, &["boss@example.org"], Some(reply("Away", "Hi", 2)));
        r.forward_window = Some(ForwardWindow {
            start_date: Some("2026-10-01".to_owned()),
            end_date: None,
            utc_offset: "+0000".to_owned(),
        });
        let script = rendered(&mut r);
        assert!(
            script.contains("    redirect :copy \"boss@example.org\";\n}"),
            "{script}"
        );
        assert!(script.contains(&format!("if not {SPAM_TEST}")), "{script}");
        assert!(script.contains("vacation :days 2"), "{script}");
        assert_eq!(script.matches("currentdate").count(), 1);
    }

    #[test]
    fn forwarding_window_can_have_only_an_end_date() {
        let mut r = rules(false, &["boss@example.org"], None);
        r.forward_window = Some(ForwardWindow {
            start_date: None,
            end_date: Some("2026-10-31".to_owned()),
            utc_offset: "+0000".to_owned(),
        });
        let script = rendered(&mut r);
        assert!(
            script.contains(
                "if allof (currentdate :zone \"+0000\" :value \"le\" \"date\" \"2026-10-31\") {"
            ),
            "{script}"
        );
        assert_eq!(script.matches("currentdate").count(), 1);
    }

    #[test]
    fn forwarding_and_vacation_have_separate_date_windows() {
        let mut away = reply("Away", "Hi", 2);
        away.start_date = Some("2026-12-01".to_owned());
        away.end_date = Some("2026-12-15".to_owned());
        away.utc_offset = "-0500".to_owned();
        let mut r = rules(false, &["boss@example.org"], Some(away));
        r.forward_window = Some(ForwardWindow {
            start_date: Some("2026-10-01".to_owned()),
            end_date: Some("2026-10-31".to_owned()),
            utc_offset: "+0300".to_owned(),
        });
        let script = rendered(&mut r);
        assert!(
            script.contains("currentdate :zone \"+0300\" :value \"ge\" \"date\" \"2026-10-01\"")
        );
        assert!(
            script.contains("currentdate :zone \"-0500\" :value \"ge\" \"date\" \"2026-12-01\"")
        );
        assert_eq!(script.matches("currentdate").count(), 4);
        assert!(
            script.find("redirect \"boss@example.org\"").unwrap()
                < script.find("vacation :days 2").unwrap()
        );
    }

    #[test]
    fn invalid_forward_windows_do_not_replace_existing_rules() {
        for (start, end, zone) in [
            (None, None, "+0000"),
            (Some("2026-11-02"), Some("2026-11-01"), "+0000"),
            (Some("2026-99-01"), None, "+0000"),
            (Some("2026-11-01"), None, "not-a-zone"),
        ] {
            let mut r = rules(false, &["boss@example.org"], None);
            r.forward_window = Some(ForwardWindow {
                start_date: start.map(str::to_owned),
                end_date: end.map(str::to_owned),
                utc_offset: zone.to_owned(),
            });
            assert!(r.validate(&own()).is_err());
        }
        let mut without_target = rules(false, &[], None);
        without_target.forward_window = Some(ForwardWindow {
            start_date: Some("2026-11-01".to_owned()),
            end_date: None,
            utc_offset: "+0000".to_owned(),
        });
        assert!(without_target.validate(&own()).is_err());
    }

    #[test]
    fn out_of_range_utc_offset_is_rejected_before_rendering() {
        for zone in ["+2460", "-2400", "+1260"] {
            let mut r = rules(false, &["boss@example.org"], None);
            r.forward_window = Some(ForwardWindow {
                start_date: Some("2026-11-01".to_owned()),
                end_date: None,
                utc_offset: zone.to_owned(),
            });
            assert!(r.validate(&own()).is_err(), "accepted {zone}");
        }
    }

    #[test]
    fn existing_markers_decode_without_forward_window() {
        let json = br#"{"keep_copy":true,"forward_to":["boss@example.org"]}"#;
        let script = format!("{MARKER_PREFIX}{}\n", URL_SAFE_NO_PAD.encode(json));
        let restored = decode_marker(&script).unwrap();
        assert_eq!(restored.forward_window, None);
        assert_eq!(restored.forward_to, ["boss@example.org"]);
    }

    #[test]
    fn neither_discards() {
        let mut r = rules(false, &[], None);
        let script = rendered(&mut r);
        assert!(script.contains("discard;"), "{script}");
    }

    #[test]
    fn auto_reply_without_a_date_window() {
        let mut r = rules(true, &[], Some(reply("Away", "I am away.", 3)));
        let script = rendered(&mut r);
        assert!(script.contains("vacation :days 3"), "{script}");
        assert!(!script.contains("currentdate"), "{script}");
        assert!(script.contains(&format!("not {SPAM_TEST}")), "{script}");
    }

    #[test]
    fn auto_reply_with_a_date_window() {
        let mut auto = reply("Away", "I am away.", 1);
        auto.start_date = Some("2026-01-01".to_owned());
        auto.end_date = Some("2026-12-31".to_owned());
        auto.utc_offset = "+0300".to_owned();
        let mut r = rules(true, &[], Some(auto));
        let script = rendered(&mut r);
        assert!(
            script.contains("currentdate :zone \"+0300\" :value \"ge\" \"date\" \"2026-01-01\""),
            "{script}"
        );
        assert!(
            script.contains("currentdate :zone \"+0300\" :value \"le\" \"date\" \"2026-12-31\""),
            "{script}"
        );
        assert!(script.contains("if allof ("), "{script}");
    }

    #[test]
    fn interval_zero_replies_to_every_message() {
        let mut r = rules(true, &[], Some(reply("Away", "I am away.", 0)));
        let script = rendered(&mut r);
        assert!(script.contains("vacation :seconds 0"), "{script}");
        assert!(script.contains("\"vacation-seconds\""), "{script}");
        assert!(!script.contains(":days"), "{script}");
    }

    #[test]
    fn subject_placeholder_uses_the_variables_extension() {
        let mut r = rules(true, &[], Some(reply("Re: {subject}", "I am away.", 0)));
        let script = rendered(&mut r);
        assert!(
            script.contains("set \"subj\" \"\";\nif header :matches \"subject\" \"*\" {"),
            "{script}"
        );
        assert!(script.contains("set \"subj\" \"${1}\";"), "{script}");
        assert!(script.contains(":subject \"Re: ${subj}\""), "{script}");
        assert!(script.contains("\"variables\""), "{script}");
    }

    #[test]
    fn fixed_subject_does_not_create_capture_variables() {
        let mut r = rules(true, &[], Some(reply("I am away", "Reply body", 1)));
        let script = rendered(&mut r);
        assert!(!script.contains("\"variables\""), "{script}");
        assert!(!script.contains("set \"subj\""), "{script}");
        assert!(script.contains(":subject \"I am away\""), "{script}");
    }

    #[test]
    fn quotes_and_backslashes_are_escaped() {
        assert_eq!(
            quote("He said \"hi\" \\ bye"),
            "\"He said \\\"hi\\\" \\\\ bye\""
        );
    }

    #[test]
    fn variable_syntax_in_user_text_is_rejected() {
        let mut subject = rules(true, &[], Some(reply("${evil}", "ok", 0)));
        assert!(subject.validate(&own()).is_err());
        let mut body = rules(true, &[], Some(reply("ok", "text ${evil}", 0)));
        assert!(body.validate(&own()).is_err());
    }

    #[test]
    fn marker_round_trips_the_model() {
        let mut auto = reply("Away", "I am away.", 2);
        auto.extra_addresses = vec!["Extra@Example.org".to_owned()];
        let mut r = rules(true, &["Boss@Example.org"], Some(auto));
        r.validate(&own()).unwrap();
        let script = r.render("me@example.com", &own());
        assert!(
            script.lines().next().unwrap().starts_with(MARKER_PREFIX),
            "{script}"
        );
        assert_eq!(decode_marker(&script), Some(r));
        assert_eq!(decode_marker("require [\"fileinto\"];"), None);
    }

    #[test]
    fn vacation_addresses_hold_own_and_extra_addresses() {
        let mut auto = reply("Away", "I am away.", 0);
        auto.extra_addresses = vec!["extra@example.org".to_owned()];
        auto.from = Some("Reply@Example.org".to_owned());
        let mut r = rules(true, &[], Some(auto));
        let mine = vec!["me@example.com".to_owned(), "alias@example.com".to_owned()];
        r.validate(&mine).unwrap();
        let script = r.render("me@example.com", &mine);
        assert!(
            script.contains(
                ":addresses [\"me@example.com\", \"alias@example.com\", \"extra@example.org\"]"
            ),
            "{script}"
        );
        assert!(script.contains(":from \"reply@example.org\""), "{script}");
    }

    #[test]
    fn a_forward_to_the_mailbox_own_address_is_rejected() {
        let mut r = rules(true, &["Me@Example.com"], None);
        assert!(r.validate(&own()).is_err());
    }

    #[test]
    fn too_many_forwards_are_rejected() {
        let addresses: Vec<String> = (0..=MAX_FORWARDS)
            .map(|i| format!("user{i}@example.org"))
            .collect();
        let mut r = DeliveryRules {
            keep_copy: true,
            forward_to: addresses,
            forward_window: None,
            condition: None,
            auto_reply: None,
            blocked_attachment_extensions: Vec::new(),
            quarantine_spam: false,
        };
        assert!(r.validate(&own()).is_err());
    }

    #[test]
    fn rendering_is_deterministic() {
        let mut auto = reply("Re: {subject}", "I am away.", 0);
        auto.start_date = Some("2026-01-01".to_owned());
        let mut r = rules(true, &["a@example.org", "b@example.org"], Some(auto));
        let first = rendered(&mut r);
        let second = r.render("me@example.com", &own());
        assert_eq!(first, second);
    }

    fn condition(
        from: Option<&str>,
        domain: Option<&str>,
        subject: Option<&str>,
    ) -> DeliveryCondition {
        DeliveryCondition {
            from: from.map(str::to_owned),
            from_domain: domain.map(str::to_owned),
            subject_contains: subject.map(str::to_owned),
        }
    }

    #[test]
    fn sender_condition_uses_native_address_is_not_regex() {
        let mut r = rules(false, &["boss@example.org"], None);
        r.condition = Some(condition(Some("Sender@Example.COM"), None, None));
        let script = rendered(&mut r);
        assert!(
            script.contains(
                "if address :all :is :comparator \"i;ascii-casemap\" \"from\" \"sender@example.com\" {"
            ),
            "{script}"
        );
        assert!(!script.contains(":regex"), "{script}");
        assert!(
            script.contains("    redirect \"boss@example.org\";\n}"),
            "{script}"
        );
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn sender_domain_condition_uses_address_domain_part() {
        let mut r = rules(true, &["boss@example.org"], None);
        r.condition = Some(condition(None, Some("Example.ORG"), None));
        let script = rendered(&mut r);
        assert!(
            script.contains(
                "if address :domain :is :comparator \"i;ascii-casemap\" \"from\" \"example.org\" {"
            ),
            "{script}"
        );
        assert!(
            script.contains("    redirect :copy \"boss@example.org\";\n}"),
            "{script}"
        );
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn subject_condition_is_case_insensitive_contains() {
        let mut r = rules(true, &[], Some(reply("Away", "Hi", 0)));
        r.condition = Some(condition(None, None, Some("  Invoice  ")));
        let script = rendered(&mut r);
        assert!(
            script.contains(
                "if header :contains :comparator \"i;ascii-casemap\" \"subject\" \"invoice\" {"
            ),
            "{script}"
        );
        // The vacation is nested inside the condition, still guarded by the spam test.
        assert!(script.contains("    if not spamtest"), "{script}");
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn all_condition_fields_are_combined_with_allof() {
        let mut r = rules(false, &["boss@example.org"], None);
        r.condition = Some(condition(
            Some("sender@example.com"),
            Some("example.com"),
            Some("bill"),
        ));
        let script = rendered(&mut r);
        assert!(
            script.contains(
                "if allof (address :all :is :comparator \"i;ascii-casemap\" \"from\" \"sender@example.com\", address :domain :is :comparator \"i;ascii-casemap\" \"from\" \"example.com\", header :contains :comparator \"i;ascii-casemap\" \"subject\" \"bill\") {"
            ),
            "{script}"
        );
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn condition_gates_discard_and_leaves_implicit_keep_outside() {
        let mut r = rules(false, &[], None);
        r.condition = Some(condition(Some("sender@example.com"), None, None));
        let script = rendered(&mut r);
        assert!(
            script.contains(
                "if address :all :is :comparator \"i;ascii-casemap\" \"from\" \"sender@example.com\" {\n    discard;\n}"
            ),
            "{script}"
        );
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn quarantine_stays_before_and_outside_the_condition() {
        let mut r = rules(false, &["boss@example.org"], None);
        r.quarantine_spam = true;
        r.blocked_attachment_extensions = vec!["exe".into()];
        r.condition = Some(condition(Some("sender@example.com"), None, None));
        let script = rendered(&mut r);
        let spam = script.find(&format!("if {SPAM_TEST} {{")).unwrap();
        let attachment = script.find("foreverypart {").unwrap();
        let condition_pos = script.find("if address :all").unwrap();
        assert!(spam < attachment && attachment < condition_pos, "{script}");
        let stop = script.rfind("stop;").unwrap();
        assert!(stop < condition_pos, "{script}");
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn condition_wraps_the_forward_window() {
        let mut r = rules(false, &["boss@example.org"], None);
        r.forward_window = Some(ForwardWindow {
            start_date: Some("2026-10-01".to_owned()),
            end_date: None,
            utc_offset: "+0000".to_owned(),
        });
        r.condition = Some(condition(None, Some("example.com"), None));
        let script = rendered(&mut r);
        assert!(
            script.contains("if address :domain :is :comparator \"i;ascii-casemap\" \"from\" \"example.com\" {\n    if allof (currentdate"),
            "{script}"
        );
        assert!(
            script.contains("        redirect \"boss@example.org\";\n    }\n}"),
            "{script}"
        );
        assert_eq!(decode_marker(&script), Some(r));
    }

    #[test]
    fn absent_condition_changes_nothing() {
        let mut plain = rules(true, &["boss@example.org"], None);
        let mut with_none = rules(true, &["boss@example.org"], None);
        with_none.condition = None;
        assert_eq!(rendered(&mut plain), rendered(&mut with_none));
    }

    #[test]
    fn empty_condition_is_rejected() {
        let mut r = rules(true, &[], None);
        r.condition = Some(condition(None, None, None));
        assert_eq!(
            r.validate(&own()).unwrap_err().code(),
            "rules.condition_empty"
        );
    }

    #[test]
    fn blank_and_overlong_condition_values_are_rejected() {
        for (code, c) in [
            ("rules.condition_from", condition(Some("   "), None, None)),
            ("rules.condition_domain", condition(None, Some(""), None)),
            (
                "rules.condition_subject",
                condition(None, None, Some(&"x".repeat(MAX_CONDITION_TEXT + 1))),
            ),
        ] {
            let mut r = rules(true, &[], None);
            r.condition = Some(c);
            assert_eq!(r.validate(&own()).unwrap_err().code(), code);
        }
    }

    #[test]
    fn invalid_condition_sender_is_rejected() {
        let mut r = rules(true, &[], None);
        r.condition = Some(condition(Some("not-an-address"), None, None));
        assert!(r.validate(&own()).is_err());
    }

    #[test]
    fn condition_domain_rejects_non_domain_values() {
        for domain in [
            "not a domain",
            "user@example.com",
            "*.example.com",
            "example..com",
            ".example.com",
            "example.com.",
            "-example.com",
            "example-.com",
        ] {
            let mut r = rules(true, &[], None);
            r.condition = Some(condition(None, Some(domain), None));
            assert_eq!(
                r.validate(&own()).unwrap_err().code(),
                "rules.condition_domain",
                "{domain}"
            );
        }
    }

    #[test]
    fn condition_domain_accepts_and_normalizes_domain_labels() {
        for domain in [
            "EXAMPLE.COM",
            "mail-1.example.com",
            "localhost",
            "пример.рф",
        ] {
            let mut r = rules(true, &[], None);
            r.condition = Some(condition(None, Some(domain), None));
            r.validate(&own()).unwrap();
            assert_eq!(
                r.condition.unwrap().from_domain.unwrap(),
                domain.to_lowercase()
            );
        }
    }

    #[test]
    fn sieve_variable_syntax_is_rejected_in_every_literal_input_path() {
        let base = rules(
            true,
            &["boss@example.org"],
            Some(reply("Re: {subject}", "Reply", 0)),
        );
        let mut inputs = Vec::new();
        let mut r = base.clone();
        r.forward_to = vec!["${1}@example.org".into()];
        inputs.push((r, own()));
        let mut r = base.clone();
        r.condition = Some(condition(Some("${1}@example.com"), None, None));
        inputs.push((r, own()));
        let mut r = base.clone();
        r.condition = Some(condition(None, None, Some("${subj}")));
        inputs.push((r, own()));
        let mut r = base.clone();
        r.auto_reply.as_mut().unwrap().from = Some("${subj}@example.com".into());
        inputs.push((r, own()));
        let mut r = base.clone();
        r.auto_reply.as_mut().unwrap().extra_addresses = vec!["${1}@example.org".into()];
        inputs.push((r, own()));
        inputs.push((base, vec!["${subj}@example.com".into()]));
        for (mut rules, addresses) in inputs {
            assert_eq!(
                rules.validate(&addresses).unwrap_err().code(),
                "validation.sieve_text"
            );
        }
    }

    #[test]
    fn condition_round_trips_through_the_marker() {
        let mut r = rules(
            true,
            &["boss@example.org"],
            Some(reply("Re: {subject}", "Hi", 0)),
        );
        r.condition = Some(condition(
            Some("sender@example.com"),
            Some("example.com"),
            Some("bill"),
        ));
        let script = rendered(&mut r);
        let decoded = decode_marker(&script).expect("marker decodes");
        assert_eq!(decoded, r);
        assert_eq!(
            decoded.condition.unwrap().subject_contains.as_deref(),
            Some("bill")
        );
    }

    #[test]
    fn non_matching_condition_keeps_the_message_locally_even_without_keep_copy() {
        // keep_copy=false and a forward target: without a condition this is a plain redirect
        // that cancels the implicit keep. With a condition, the redirect only runs when it
        // matches, so a non-matching message is delivered locally (implicit keep).
        let mut r = rules(false, &["boss@example.org"], None);
        r.condition = Some(condition(Some("sender@example.com"), None, None));
        let script = rendered(&mut r);
        let redirect = script.find("redirect \"boss@example.org\";").unwrap();
        let close = script.find("\n}").unwrap();
        assert!(redirect < close, "{script}");
        // The only redirect in the script is inside the condition block.
        assert_eq!(script.matches("redirect").count(), 1, "{script}");
        assert_eq!(script.matches("discard;").count(), 0, "{script}");
    }

    #[test]
    fn condition_without_gated_actions_emits_no_block() {
        // keep_copy=true with no forwards and no auto-reply gates nothing, so the condition
        // must not add an empty `if` block.
        let mut r = rules(true, &[], None);
        r.condition = Some(condition(Some("sender@example.com"), None, None));
        let script = rendered(&mut r);
        assert!(!script.contains("if address"), "{script}");
        assert!(!script.contains("allof (address"), "{script}");
        assert_eq!(decode_marker(&script), Some(r));
    }
}
