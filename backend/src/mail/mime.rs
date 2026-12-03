//! Typed native Email/create bodies. Stalwart builds the RFC 5322/MIME message.

use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use utoipa::ToSchema;

/// Combined decoded size bound for the plain and rich alternatives. The same bound
/// gates draft restoration, so a restorable draft can always be written back.
pub(crate) const BODY_BYTES_MAX: usize = 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComposeAddress {
    pub(crate) name: Option<String>,
    pub(crate) email: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComposeAttachment {
    pub(crate) blob_id: String,
    /// Native filename, if present. Unnamed parts stay unnamed when written back.
    pub(crate) name: Option<String>,
    pub(crate) mime: String,
    /// Content-ID referenced from the rich body (`cid:`), stored without the angle
    /// brackets. Present only when the owning source, previous draft or upload carries
    /// one the composer can reproduce verbatim; a regular upload leaves it empty.
    #[serde(default)]
    pub(crate) cid: Option<String>,
    /// Presents the part as `Content-Disposition: inline`. Set only for a part the
    /// source declared inline; an ordinary upload or plain conversion stays a file.
    #[serde(default)]
    pub(crate) inline: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Compose {
    pub(crate) identity_id: String,
    #[serde(default)]
    pub(crate) to: Vec<ComposeAddress>,
    #[serde(default)]
    pub(crate) cc: Vec<ComposeAddress>,
    #[serde(default)]
    pub(crate) bcc: Vec<ComposeAddress>,
    pub(crate) subject: String,
    pub(crate) text: String,
    /// Optional rich alternative. Present only when the composer is in rich mode;
    /// a missing or `null` value keeps the plain-text-only native message.
    #[serde(default)]
    pub(crate) html: Option<String>,
    #[serde(default)]
    pub(crate) attachments: Vec<ComposeAttachment>,
    /// Owner-checked source message; references are resolved server-side.
    pub(crate) reply_to_message: Option<String>,
    /// Owner-checked source message whose parts this compose forwards. It grants
    /// ownership of the referenced parts only: never a reply thread, never an
    /// `inReplyTo`/`references` header and never blanket access to source blobs.
    pub(crate) forward_of_message: Option<String>,
}

pub(crate) fn validate_address(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && local.len() <= 64
        && value.len() <= 254
        && local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&b))
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// A Content-ID the composer can write back without ambiguity: the bare id (no angle
/// brackets), no control characters, whitespace or a second set of brackets, bounded.
pub(crate) fn valid_cid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && !value
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '<' | '>' | ',' | '"'))
}

/// Native Content-ID values may include one matching pair of wire brackets.
pub(crate) fn bare_cid(value: &str) -> Option<&str> {
    let value = if let Some(inner) = value.strip_prefix('<') {
        inner.strip_suffix('>')?
    } else {
        value
    };
    valid_cid(value).then_some(value)
}

impl Compose {
    pub(crate) fn validate(&self, sending: bool) -> AppResult<()> {
        let count = self.to.len() + self.cc.len() + self.bcc.len();
        if count > 100
            || (sending && count == 0)
            || self.subject.len() > 998
            || self.subject.chars().any(char::is_control)
            || self.text.len() > BODY_BYTES_MAX
            || self
                .html
                .as_deref()
                .is_some_and(|html| self.text.len().saturating_add(html.len()) > BODY_BYTES_MAX)
            || self.attachments.len() > 20
            || self.identity_id.is_empty()
            || (self.forward_of_message.is_some() && self.reply_to_message.is_some())
        {
            return Err(AppError::invalid(
                "mail.invalid_compose",
                "Invalid message fields",
            ));
        }
        for address in self.to.iter().chain(&self.cc).chain(&self.bcc) {
            if !validate_address(&address.email)
                || address
                    .name
                    .as_ref()
                    .is_some_and(|name| name.len() > 256 || name.chars().any(char::is_control))
            {
                return Err(AppError::invalid(
                    "mail.invalid_address",
                    "Invalid recipient address",
                ));
            }
        }
        let mut cids = BTreeSet::new();
        for file in &self.attachments {
            if file.blob_id.is_empty()
                || file.blob_id.len() > 512
                || file.name.as_ref().is_some_and(|name| {
                    name.is_empty() || name.len() > 256 || name.chars().any(char::is_control)
                })
                || !file.mime.contains('/')
                || file.mime.len() > 128
                || !file
                    .mime
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/.-+".contains(&b))
            {
                return Err(AppError::invalid(
                    "mail.invalid_attachment",
                    "Invalid attachment",
                ));
            }
            // A `cid` is only ever a bare Content-ID; duplicates or injected headers
            // would make one part the ambiguous target of a `cid:` reference.
            if let Some(cid) = &file.cid
                && (!valid_cid(cid) || !cids.insert(cid.as_str()))
            {
                return Err(AppError::invalid(
                    "mail.invalid_attachment",
                    "Invalid or duplicate attachment content id",
                ));
            }
        }
        Ok(())
    }

    /// Bcc is persisted only on drafts; submission uses an explicit private envelope.
    pub(crate) fn email(&self, mailbox: &str, from: &ComposeAddress, draft: bool) -> Value {
        let mut email = json!({
            "mailboxIds": {mailbox: true}, "keywords": {"$draft": true, "$seen": true},
            "from": [from], "to": self.to, "cc": self.cc, "subject": self.subject,
            "textBody": [{"partId": "text", "type": "text/plain"}],
            "bodyValues": {"text": {"value": self.text, "isEncodingProblem": false, "isTruncated": false}},
            "attachments": self.attachments.iter().map(|file| {
                let mut part = json!({
                    "blobId": file.blob_id, "type": file.mime,
                    "disposition": if file.inline { "inline" } else { "attachment" }
                });
                if let Some(name) = &file.name {
                    part["name"] = json!(name);
                }
                if let Some(cid) = &file.cid {
                    part["cid"] = json!(cid);
                }
                part
            }).collect::<Vec<_>>()
        });
        // The rich alternative is a separate `text/html` body part, never a second
        // `text/plain` one: the two forms stay independently decodable.
        if let Some(html) = &self.html {
            email["htmlBody"] = json!([{"partId": "html", "type": "text/html"}]);
            email["bodyValues"]["html"] =
                json!({"value": html, "isEncodingProblem": false, "isTruncated": false});
        }
        if draft {
            email["bcc"] = json!(self.bcc);
        }
        email
    }

    pub(crate) fn envelope(&self, from: &str) -> Value {
        let mut seen = BTreeSet::new();
        let recipients: Vec<_> = self
            .to
            .iter()
            .chain(&self.cc)
            .chain(&self.bcc)
            .filter(|address| seen.insert(address.email.to_ascii_lowercase()))
            .map(|address| json!({"email": address.email}))
            .collect();
        json!({"mailFrom": {"email": from}, "rcptTo": recipients})
    }
}

pub(crate) fn reply_recipients(
    source: &Value,
    own: &[String],
    all: bool,
) -> (Vec<ComposeAddress>, Vec<ComposeAddress>) {
    let mut seen: BTreeSet<_> = own.iter().map(|email| email.to_ascii_lowercase()).collect();
    let addresses = |value: &Value, seen: &mut BTreeSet<String>| -> Vec<ComposeAddress> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|address| {
                let email = address["email"].as_str()?;
                if !validate_address(email) || !seen.insert(email.to_ascii_lowercase()) {
                    return None;
                }
                Some(ComposeAddress {
                    name: address["name"].as_str().map(str::to_owned),
                    email: email.into(),
                })
            })
            .collect()
    };
    let primary = if source["replyTo"].as_array().is_some_and(|a| !a.is_empty()) {
        &source["replyTo"]
    } else {
        &source["from"]
    };
    let mut to = addresses(primary, &mut seen);
    let cc = if all {
        to.extend(addresses(&source["to"], &mut seen));
        addresses(&source["cc"], &mut seen)
    } else {
        Vec::new()
    };
    (to, cc)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn compose() -> Compose {
        serde_json::from_value(
            json!({"identity_id": "i", "to": [{"email": "to@example.org"}],
            "bcc": [{"email": "private@example.org"}], "subject": "Hello", "text": "Unicode: ☃"}),
        )
        .unwrap()
    }
    #[test]
    fn native_body_and_private_bcc_envelope() {
        let compose = compose();
        compose.validate(true).unwrap();
        let from = ComposeAddress {
            name: None,
            email: "me@example.org".into(),
        };
        let email = compose.email("drafts", &from, false);
        assert!(email.get("bcc").is_none());
        assert_eq!(email["textBody"][0]["partId"], "text");
        assert_eq!(email["bodyValues"]["text"]["value"], "Unicode: ☃");
        assert!(email.get("htmlBody").is_none());
        assert_eq!(
            compose.email("drafts", &from, true)["bcc"][0]["email"],
            "private@example.org"
        );
        assert_eq!(
            compose.envelope(&from.email)["rcptTo"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
    #[test]
    fn rich_alternative_adds_a_separate_html_body_part() {
        let mut compose = compose();
        compose.html = Some("<p>Unicode: ☃</p>".into());
        compose.validate(true).unwrap();
        let from = ComposeAddress {
            name: None,
            email: "me@example.org".into(),
        };
        let email = compose.email("drafts", &from, true);
        assert_eq!(email["textBody"][0]["type"], "text/plain");
        assert_eq!(email["htmlBody"][0]["partId"], "html");
        assert_eq!(email["htmlBody"][0]["type"], "text/html");
        assert_eq!(email["bodyValues"]["html"]["value"], "<p>Unicode: ☃</p>");
        assert_eq!(email["bodyValues"]["html"]["isTruncated"], false);
        // The rich form must never be smuggled in as a second text/plain part.
        assert_eq!(email["textBody"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn inline_attachment_maps_cid_and_disposition_and_forward_emits_no_thread_headers() {
        let mut compose = compose();
        compose.attachments = vec![
            ComposeAttachment {
                blob_id: "b-img".into(),
                name: Some("logo.png".into()),
                mime: "image/png".into(),
                cid: Some("pic@example.org".into()),
                inline: true,
            },
            ComposeAttachment {
                blob_id: "b-file".into(),
                name: Some("report.pdf".into()),
                mime: "application/pdf".into(),
                cid: None,
                inline: false,
            },
        ];
        // A forward is ownership of parts only; it must never become a reply thread.
        compose.forward_of_message = Some("source-message".into());
        compose.reply_to_message = None;
        compose.validate(false).unwrap();
        let from = ComposeAddress {
            name: None,
            email: "me@example.org".into(),
        };
        let email = compose.email("drafts", &from, true);
        assert_eq!(email["attachments"][0]["cid"], "pic@example.org");
        assert_eq!(email["attachments"][0]["disposition"], "inline");
        assert!(email["attachments"][1].get("cid").is_none());
        assert_eq!(email["attachments"][1]["disposition"], "attachment");
        assert!(email.get("inReplyTo").is_none());
        assert!(email.get("references").is_none());
        compose.attachments[0].name = None;
        let unnamed = compose.email("drafts", &from, true);
        assert!(unnamed["attachments"][0].get("name").is_none());
        assert_eq!(unnamed["attachments"][0]["cid"], "pic@example.org");
        compose.attachments[0].cid = None;
        compose.validate(false).unwrap();
        let unreferenced = compose.email("drafts", &from, true);
        assert!(unreferenced["attachments"][0].get("cid").is_none());
        assert_eq!(unreferenced["attachments"][0]["disposition"], "inline");
        compose.reply_to_message = Some("reply-source".into());
        assert_eq!(
            compose.validate(false).unwrap_err().code(),
            "mail.invalid_compose"
        );
    }

    #[test]
    fn cid_injection_and_duplicates_are_rejected() {
        let attachment = |cid: Option<&str>, inline: bool| ComposeAttachment {
            blob_id: "b".into(),
            name: Some("a.png".into()),
            mime: "image/png".into(),
            cid: cid.map(str::to_owned),
            inline,
        };
        for files in [
            vec![attachment(
                Some("pic@example.org\r\nBcc: bad@example.org"),
                true,
            )],
            vec![attachment(Some("a b@example.org"), true)],
            vec![attachment(Some("pic\u{2028}@example.org"), true)],
            vec![attachment(Some("<pic@example.org>"), true)],
            vec![
                attachment(Some("pic@example.org"), true),
                attachment(Some("pic@example.org"), false),
            ],
        ] {
            let mut compose = compose();
            compose.attachments = files;
            let error = compose.validate(false).unwrap_err();
            assert_eq!(error.code(), "mail.invalid_attachment", "{compose:?}");
        }
    }

    #[test]
    fn combined_alternatives_are_bounded_and_html_is_optional() {
        // A null html keeps the plain message; the schema accepts absent and null alike.
        let plain: Compose = serde_json::from_value(json!({
            "identity_id": "i", "subject": "s", "text": "t", "html": null
        }))
        .unwrap();
        assert!(plain.html.is_none());
        let absent: Compose = serde_json::from_value(json!({
            "identity_id": "i", "subject": "s", "text": "t"
        }))
        .unwrap();
        assert!(absent.html.is_none());
        let mut over = compose();
        over.html = Some("h".repeat(BODY_BYTES_MAX));
        assert!(
            over.validate(false).is_err(),
            "combined body must be bounded"
        );
        over.html = Some(String::new());
        assert!(over.validate(false).is_ok());
    }
    #[test]
    fn rejects_header_injection_and_invalid_addresses() {
        for email in [
            "x@example.org\r\nBcc: bad@example.org",
            "a@@example.org",
            ".a@example.org",
            "a@-example.org",
        ] {
            assert!(!validate_address(email));
        }
        let mut compose = compose();
        compose.subject = "hello\r\nBcc: bad@example.org".into();
        assert!(compose.validate(true).is_err());
    }
    #[test]
    fn reply_all_deduplicates_and_excludes_own_addresses_and_bcc() {
        let source = json!({"from": [{"email": "sender@example.org"}],
            "replyTo": [{"email": "reply@example.org"}],
            "to": [{"email": "ME@example.org"}, {"email": "reply@example.org"}],
            "cc": [{"email": "other@example.org"}], "bcc": [{"email": "private@example.org"}]});
        let (to, cc) = reply_recipients(&source, &["me@example.org".into()], true);
        assert_eq!(to.len(), 1);
        assert_eq!(to[0].email, "reply@example.org");
        assert_eq!(cc.len(), 1);
        assert_eq!(cc[0].email, "other@example.org");
    }
}
