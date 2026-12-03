//! Decode a bounded subset of the native text formatter without exposing payloads.

use super::operations::{LogDetail, native_event_category};

const MAX_INPUT: usize = 16_384;
const MAX_VALUE: usize = 1024;
const MAX_ITEMS: usize = 64;
const MAX_DEPTH: usize = 4;

// Only native keys with an operational meaning are projected. Unknown keys are omitted.
fn permitted(key: &str) -> bool {
    matches!(
        key,
        "accountName"
            | "accountId"
            | "blobId"
            | "changeId"
            | "code"
            | "collection"
            | "details"
            | "documentId"
            | "domain"
            | "due"
            | "elapsed"
            | "expires"
            | "from"
            | "hostname"
            | "id"
            | "limit"
            | "listenerId"
            | "localIp"
            | "localPort"
            | "mailboxName"
            | "mailboxId"
            | "messageId"
            | "nextDsn"
            | "nextRetry"
            | "path"
            | "policy"
            | "queueId"
            | "rangeFrom"
            | "rangeTo"
            | "reason"
            | "remoteIp"
            | "remotePort"
            | "reportId"
            | "result"
            | "size"
            | "spanId"
            | "strict"
            | "tls"
            | "to"
            | "total"
            | "totalFailures"
            | "totalSuccesses"
            | "type"
            | "uid"
            | "uidNext"
            | "uidValidity"
            | "validFrom"
            | "validTo"
            | "version"
            | "queueName"
            | "objectType"
            | "nodeId"
            | "remoteNodeId"
            | "taskId"
            | "partition"
            | "index"
            | "attempt"
            | "used"
            | "period"
            | "retryAfter"
            | "address"
            | "ip"
            | "cipher"
            | "resourceUid"
    )
}

// Delimiters are recognized only outside quoted strings and balanced containers.
fn split(input: &str) -> Option<Vec<&str>> {
    let mut result = Vec::new();
    let mut stack = Vec::new();
    let mut quoted = false;
    let mut escape = false;
    let mut start = 0;
    for (i, c) in input.char_indices() {
        if quoted {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '[' | '{' => {
                stack.push(c);
                if stack.len() > MAX_DEPTH {
                    return None;
                }
            }
            ']' | '}' => {
                if stack.pop() != Some(if c == ']' { '[' } else { '{' }) {
                    return None;
                }
            }
            ',' if stack.is_empty() => {
                result.push(input[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    if quoted || !stack.is_empty() {
        return None;
    }
    result.push(input[start..].trim());
    Some(result)
}

fn safe(value: &str) -> bool {
    if value.len() > MAX_VALUE || value.chars().any(char::is_control) {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    // Only exact, credential-free status phrases are exempted. A general
    // natural-language classifier cannot distinguish a secret from prose.
    if matches!(
        lower.trim(),
        "invalid credentials"
            | "credentials expired"
            | "token expired"
            | "invalid token"
            | "invalid password"
            | "password expired"
    ) {
        return true;
    }
    // Free-form text can embed credentials or a URL; discard the whole value rather
    // than attempting to repair an ambiguous assignment or authorization header.
    !lower.contains('=')
        && !lower.contains("\\u")
        && !lower.contains("\\x")
        && !lower.contains("base64:")
        && !lower.contains("basic ")
        && !lower.contains("bearer ")
        && !lower.contains("password")
        && !lower.contains("passwd")
        && !lower.contains("api-key")
        && !lower.contains("api_key")
        && !lower.contains("apikey")
        && !lower.contains("access key")
        && !lower.contains("secret")
        && !lower.contains("token")
        && !lower.contains("credential")
        && !lower.contains("authorization")
        && !lower.contains("://")
}

fn decoded_scalar(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let decoded = if value.starts_with('"') {
        serde_json::from_str::<String>(value).ok()?
    } else {
        if value.contains(['"', '{', '}', '[', ']']) {
            return None;
        }
        value.to_owned()
    };
    (decoded.len() <= MAX_VALUE && !decoded.chars().any(char::is_control)).then_some(decoded)
}

fn scalar(value: &str) -> Option<String> {
    decoded_scalar(value).filter(|decoded| safe(decoded))
}

fn fields(
    input: &str,
    depth: usize,
    context: (&str, bool),
    output: &mut Vec<LogDetail>,
    omitted: &mut bool,
    count: &mut usize,
) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    for field in split(input)? {
        *count += 1;
        if *count > MAX_ITEMS {
            return None;
        }
        let (key, value) = field.split_once(" = ")?;
        if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        let name = format!("{}{key}", context.0);
        if key == "causedBy" && value.starts_with('"') {
            *omitted = true;
        } else if key == "causedBy" {
            // The formatter's nested event description is not itself a named value.
            let (header, inner) = if let Some(open) = value.find('{') {
                if !value.ends_with('}') {
                    return None;
                }
                (
                    value[..open].trim(),
                    Some(&value[open + 1..value.len() - 1]),
                )
            } else {
                (value.trim(), None)
            };
            let (description, event) = header.rsplit_once(" (")?;
            let event = event.strip_suffix(')')?;
            let category = native_event_category(event)?;
            if description.is_empty() {
                return None;
            }
            output.push(LogDetail {
                key: name.clone(),
                value: event.into(),
            });
            if let Some(inner) = inner.filter(|inner| !inner.trim().is_empty()) {
                fields(
                    inner,
                    depth + 1,
                    (&format!("{name}."), context.1 || category == "auth"),
                    output,
                    omitted,
                    count,
                )?;
            }
        } else if context.1 && matches!(key, "details" | "result") {
            *omitted = true;
        } else if context.1 && key == "reason" {
            // Authentication can move opaque details into reason. Only known
            // literal status messages are safe, including under nested causes.
            if let Some(value) = decoded_scalar(value).filter(|value| auth_reason(value)) {
                output.push(LogDetail { key: name, value });
            } else {
                *omitted = true;
            }
        } else if value.find('{').is_some_and(|_| !value.starts_with('"')) || !permitted(key) {
            *omitted = true;
        } else if value.starts_with('[') && value.ends_with(']') {
            let inner = &value[1..value.len() - 1];
            let mut values = Vec::new();
            if !inner.trim().is_empty() {
                for item in split(inner)? {
                    *count += 1;
                    if *count > MAX_ITEMS {
                        return None;
                    }
                    values.push(scalar(item)?);
                }
            }
            let joined = values.join(", ");
            if safe(&joined) {
                output.push(LogDetail {
                    key: name,
                    value: joined,
                });
            } else {
                *omitted = true;
            }
        } else if let Some(value) = scalar(value) {
            output.push(LogDetail { key: name, value });
        } else {
            *omitted = true;
        }
    }
    Some(())
}

fn auth_reason(value: &str) -> bool {
    matches!(
        value,
        "Invalid credentials"
            | "Credentials expired"
            | "Token expired"
            | "Invalid token"
            | "Invalid password"
            | "Password expired"
            | "Authentication failed"
            | "Account not found"
            | "Account not found in registry"
            | "Password credential not found for account"
            | "MFA token required"
            | "Fallback admin authentication failed"
            | "App passwords cannot be used for impersonation"
            | "App password authentication failed: account not found"
            | "Credential has expired"
            | "Invalid credential secret"
            | "Credential not found for account"
            | "Account not found for credential"
            | "Domain not found"
    )
}

pub(super) fn decode(input: &str, root_category: Option<&str>) -> (Vec<LogDetail>, bool) {
    if input.is_empty() {
        return (Vec::new(), false);
    }
    if input.len() > MAX_INPUT {
        return (Vec::new(), true);
    }
    let mut output = Vec::new();
    let mut omitted = false;
    if fields(
        input,
        0,
        ("", root_category.is_none_or(|c| c == "auth")),
        &mut output,
        &mut omitted,
        &mut 0,
    )
    .is_none()
    {
        // A malformed field makes boundaries ambiguous; do not return partial values.
        return (Vec::new(), true);
    }
    (output, omitted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(input: &str) -> (Vec<LogDetail>, bool) {
        super::decode(input, Some("store"))
    }

    #[test]
    fn operational_fields_and_nested_values_survive() {
        let (fields, omitted) = decode(
            r#"accountName = "user@example.com", remoteIp = 192.0.2.1, from = "sender@example.org", mailboxName = "Inbox, \"quoted\"", queueId = 123, to = [ "a@example.com", "b@example.com" ], causedBy = failure (store.error) { reason = "disk full", mailboxId = 42 }"#,
        );
        assert!(!omitted);
        assert_eq!(fields.len(), 9);
        assert_eq!(fields[3].value, "Inbox, \"quoted\"");
        assert_eq!(fields[5].value, "a@example.com, b@example.com");
        assert_eq!(
            (&*fields[6].key, &*fields[6].value),
            ("causedBy", "store.error")
        );
        assert_eq!(
            (&*fields[7].key, &*fields[7].value),
            ("causedBy.reason", "disk full")
        );
        assert_eq!(
            (&*fields[8].key, &*fields[8].value),
            ("causedBy.mailboxId", "42")
        );
    }

    #[test]
    fn nested_causes_preserve_only_validated_codes_and_prefixed_fields() {
        let (fields, omitted) = decode(
            r#"reason = "root", causedBy = private description (store.error) { reason = "disk full", causedBy = another private description (io.failed) { reason = "busy" } }"#,
        );
        assert!(!omitted);
        assert_eq!(
            fields
                .iter()
                .map(|f| (f.key.as_str(), f.value.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("reason", "root"),
                ("causedBy", "store.error"),
                ("causedBy.reason", "disk full"),
                ("causedBy.causedBy", "io.failed"),
                ("causedBy.causedBy.reason", "busy")
            ]
        );
        for code in [
            "store..error",
            ".error",
            "store.",
            "store.error.more",
            "store.Bad",
        ] {
            let raw = format!("causedBy = description ({code}) {{ reason = ok }}");
            let (fields, omitted) = decode(&raw);
            assert!(omitted, "{code}");
            assert!(fields.is_empty());
        }
    }

    #[test]
    fn only_exact_benign_credential_statuses_are_disclosed() {
        for status in [
            "Invalid credentials",
            "Token expired",
            "Invalid password",
            "Password expired",
        ] {
            let (fields, omitted) = decode(&format!("reason = \"{status}\""));
            assert!(!omitted);
            assert_eq!(fields[0].value, status);
        }
        for value in [
            r"password: example",
            r#"\"password\": \"example\""#,
            "Authorization: Basic example",
            "Bearer example",
            "https://user:pass@example.com/path",
            "https://example.com/?token=example",
            r"pass\u0077ord: example",
            "Invalid credentials example",
            "Token expired: example",
        ] {
            let encoded = serde_json::to_string(value).unwrap();
            let (fields, omitted) = decode(&format!("reason = {encoded}"));
            assert!(omitted, "{value}");
            assert!(fields.is_empty());
        }
        let (fields, omitted) = decode(r#"reason = "pass\u0077ord: example""#);
        assert!(omitted);
        assert!(fields.is_empty());
    }

    #[test]
    fn unsafe_array_discards_the_entire_record() {
        let (fields, omitted) = decode(
            r#"accountName = "user@example.com", to = [ "a@example.com", "Bearer example" ]"#,
        );
        assert!(omitted);
        assert!(fields.is_empty());
    }

    #[test]
    fn limits_accept_the_boundary_and_reject_the_next_item_or_level() {
        let at_limit = vec!["id = 1"; MAX_ITEMS].join(", ");
        assert_eq!(decode(&at_limit).0.len(), MAX_ITEMS);
        assert!(decode(&format!("{at_limit}, id = 1")).1);
        let value = "x".repeat(MAX_VALUE);
        assert!(!decode(&format!("reason = \"{value}\"")).1);
        assert!(decode(&format!("reason = \"{value}x\"")).1);
        let at_input_limit = format!("unknown = {}", "x".repeat(MAX_INPUT - "unknown = ".len()));
        assert_eq!(at_input_limit.len(), MAX_INPUT);
        assert!(decode(&at_input_limit).1); // Unknown field, but the input is accepted.
        let known_at_limit = format!(
            "{}{}",
            vec!["id = 1"; 16].join(", "),
            " ".repeat(MAX_INPUT - vec!["id = 1"; 16].join(", ").len())
        );
        assert!(!decode(&known_at_limit).1);
        assert!(decode(&format!("{known_at_limit} ")).1);
        let nest = |n: usize| {
            (0..n).fold("reason = ok".to_owned(), |inner, _| {
                format!("causedBy = failure (store.error) {{ {inner} }}")
            })
        };
        assert!(!decode(&nest(MAX_DEPTH)).1);
        assert!(decode(&nest(MAX_DEPTH + 1)).1);
    }

    #[test]
    fn native_escaped_strings_are_decoded_before_safety_checks() {
        let (fields, omitted) =
            decode(r#"mailboxName = "Inbox, \"quoted\" \\ folder", reason = "Disk \u0066ull""#);
        assert!(!omitted);
        assert_eq!(fields[0].value, "Inbox, \"quoted\" \\ folder");
        assert_eq!(fields[1].value, "Disk full");
        for raw in [
            r#"reason = "unterminated\""#,
            r#"reason = "bad\qescape""#,
            "reason = [ \"ok\", \"unterminated ]",
            "causedBy = bad (store.error.extra) { reason = ok }",
        ] {
            let (fields, omitted) = decode(raw);
            assert!(omitted, "{raw}");
            assert!(fields.is_empty());
        }
    }

    #[test]
    fn payloads_credentials_and_ambiguous_values_are_omitted() {
        for raw in [
            r#"contents = "private body", headers = "private headers", script = "private script", password = "private credential""#,
            r#"reason = "password=hunter", details = "Bearer abc", result = "https://user:pass@example.com/?token=abc""#,
            r#"query = nested (store.error) { accountName = "private body" }"#,
        ] {
            let (fields, omitted) = decode(raw);
            assert!(omitted);
            assert!(fields.is_empty());
        }
    }

    #[test]
    fn auth_context_keeps_literal_statuses_but_not_opaque_values() {
        for reason in [
            "MFA token required",
            "Invalid credential secret",
            "Credential has expired",
        ] {
            let raw = format!(
                "remoteIp = 192.0.2.1, reason = {reason:?}, details = \"OPAQUE_SENTINEL\", result = \"OPAQUE_SENTINEL\""
            );
            let (fields, omitted) = super::decode(&raw, Some("auth"));
            assert!(omitted);
            assert_eq!(fields.len(), 2);
            assert_eq!(fields[1].value, reason);
            assert!(
                !fields
                    .iter()
                    .any(|field| field.value.contains("OPAQUE_SENTINEL"))
            );
        }
    }

    #[test]
    fn malformed_and_bounded_input_fails_closed() {
        for raw in [
            "reason = \"truncated",
            "accountName = ok, broken",
            "reason = [ [ [ [ [ x ] ] ] ] ]",
            &"x".repeat(MAX_INPUT + 1),
            &format!("reason = \"{}\"", "x".repeat(MAX_VALUE + 1)),
        ] {
            let (fields, omitted) = decode(raw);
            assert!(omitted, "{raw}");
            assert!(fields.is_empty());
        }
        assert!(decode(&vec!["id = 1"; MAX_ITEMS + 1].join(", ")).1);
        assert!(!decode("").1);
    }
}
