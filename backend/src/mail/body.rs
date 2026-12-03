//! Lossless reconstruction of a native draft into the simple text + rich compose form.
//!
//! Saving a draft is create-then-destroy: the replacement is written and the previous
//! message destroyed. Restoration therefore has to be exact. A message is restorable
//! only when its body maps onto at most one `text/plain` and at most one `text/html`
//! part, each with a complete body value, plus attachments. Every attachment — regular
//! or inline — must carry a MIME type. Optional filenames and Content-IDs stay
//! optional. Anything else — several
//! plain parts, exotic body leaves, truncated or encoding-problem values, a missing MIME, a duplicate blob or
//! Content-ID, an injected `cid` — is refused with `mail.unsupported_draft` rather than
//! silently flattened, dropped or shortened.

use crate::error::{AppError, AppResult};
use serde_json::Value;
use std::collections::BTreeSet;

use super::mime::{BODY_BYTES_MAX, ComposeAttachment, bare_cid};

/// The bodies and attachments of a restorable draft. The combined body size stays
/// within `BODY_BYTES_MAX`, so the restored compose can always be written back with
/// `Compose::validate`.
#[derive(Debug)]
pub(crate) struct DraftBodies {
    pub(crate) text: String,
    pub(crate) html: Option<String>,
    pub(crate) attachments: Vec<ComposeAttachment>,
}

pub(crate) const MAX_BODY_VALUE_BYTES: u64 = BODY_BYTES_MAX as u64;

fn unsupported() -> AppError {
    AppError::invalid(
        "mail.unsupported_draft",
        "This draft's MIME structure cannot be edited here without loss",
    )
}

/// One alternative read from `bodyValues`; a missing or non-string value is an unknown
/// shape, never an empty body.
fn body_value(value: &Value, part: &Value) -> AppResult<String> {
    let part_id = part["partId"].as_str().ok_or_else(unsupported)?;
    let body = value["bodyValues"].get(part_id).ok_or_else(unsupported)?;
    if ["isTruncated", "isEncodingProblem"]
        .iter()
        .any(|key| !matches!(body.get(*key), None | Some(Value::Bool(false))))
    {
        return Err(unsupported());
    }
    let text = body["value"].as_str().ok_or_else(unsupported)?;
    Ok(text.to_owned())
}

/// Projections may alias the same physical leaf, but must not change its metadata.
fn same_part(leaf: &Value, projection: &Value) -> bool {
    projection.is_object()
        && projection["subParts"].as_array().is_none_or(Vec::is_empty)
        && [
            "partId",
            "blobId",
            "type",
            "charset",
            "name",
            "cid",
            "disposition",
            "size",
            "language",
            "location",
        ]
        .iter()
        .all(|key| leaf[*key] == projection[*key])
}

/// A part that carries its own blob is a leaf; a container recurses into its sub-parts.
fn collect_leaves<'a>(part: &'a Value, out: &mut Vec<&'a Value>) -> AppResult<()> {
    let mime = part["type"].as_str().map(str::to_ascii_lowercase);
    let supported = matches!(
        mime.as_deref(),
        Some("multipart/mixed" | "multipart/alternative" | "multipart/related")
    );
    // Known leaves do not make a signed/encrypted or other unsupported container
    // reproducible: flattening would remove the original container's semantics.
    if mime
        .as_deref()
        .is_some_and(|mime| mime.starts_with("multipart/"))
        && !supported
    {
        return Err(unsupported());
    }
    if part.get("blobId").is_some_and(Value::is_string) {
        if supported
            || part["subParts"]
                .as_array()
                .is_some_and(|sub| !sub.is_empty())
        {
            return Err(unsupported());
        }
        out.push(part);
        return Ok(());
    }
    match part["subParts"].as_array() {
        Some(sub) if !sub.is_empty() => {
            if !supported {
                return Err(unsupported());
            }
            for child in sub {
                collect_leaves(child, out)?;
            }
        }
        _ => out.push(part),
    }
    Ok(())
}

/// Files and non-text inline body parts form one attachment inventory. A physical
/// inline part may appear in both display projections without being in `attachments`.
fn attachment_parts(value: &Value) -> AppResult<Vec<&Value>> {
    let mut parts: Vec<&Value> = Vec::new();
    for key in ["attachments", "textBody", "htmlBody"] {
        let projected = match value.get(key) {
            None => continue,
            Some(Value::Array(parts)) => parts,
            _ => return Err(unsupported()),
        };
        let mut ids = BTreeSet::new();
        for part in projected {
            if !part.is_object() {
                return Err(unsupported());
            }
            if key == "attachments" {
                parts.push(part);
                continue;
            }
            if part["disposition"] != "inline"
                || matches!(part["type"].as_str(), Some("text/plain" | "text/html"))
            {
                continue;
            }
            let id = part["partId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(unsupported)?;
            if !ids.insert(id) {
                return Err(unsupported());
            }
            if let Some(existing) = parts.iter().find(|existing| existing["partId"] == id) {
                if !same_part(existing, part) {
                    return Err(unsupported());
                }
            } else {
                parts.push(part);
            }
        }
    }
    if parts.len() > 20 {
        return Err(unsupported());
    }
    Ok(parts)
}

/// Decode each selected file with its MIME type, optional name/CID and inline flag.
/// Missing required metadata, a duplicate
/// blob or Content-ID, or an injected Content-ID is refused rather than dropped.
pub(crate) fn restore_attachments(value: &Value) -> AppResult<Vec<ComposeAttachment>> {
    restore_attachment_parts(&attachment_parts(value)?)
}

fn restore_attachment_parts(parts: &[&Value]) -> AppResult<Vec<ComposeAttachment>> {
    let mut out = Vec::new();
    let mut blobs = BTreeSet::new();
    let mut cids = BTreeSet::new();
    for part in parts {
        // Content-Location can bind relative HTML URLs; this compose cannot emit it.
        if !matches!(part.get("location"), None | Some(Value::Null)) {
            return Err(unsupported());
        }
        let blob = part["blobId"]
            .as_str()
            .filter(|blob| {
                !blob.is_empty() && blob.len() <= 512 && !blob.chars().any(char::is_control)
            })
            .ok_or_else(unsupported)?;
        if !blobs.insert(blob) {
            return Err(unsupported());
        }
        let name = match part.get("name") {
            None | Some(Value::Null) => None,
            Some(Value::String(name))
                if !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control) =>
            {
                Some(name.clone())
            }
            _ => return Err(unsupported()),
        };
        let mime = part["type"]
            .as_str()
            .filter(|mime| {
                mime.contains('/')
                    && mime.len() <= 128
                    && mime
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"/.-+".contains(&b))
            })
            .ok_or_else(unsupported)?;
        let cid = match part.get("cid") {
            Some(Value::String(raw)) => {
                let cid = bare_cid(raw).ok_or_else(unsupported)?;
                if !cids.insert(cid.to_owned()) {
                    return Err(unsupported());
                }
                Some(cid.to_owned())
            }
            None | Some(Value::Null) => None,
            _ => return Err(unsupported()),
        };
        let inline = match part.get("disposition") {
            Some(Value::String(value)) if value == "inline" => true,
            None | Some(Value::Null) => false,
            Some(Value::String(value)) if value == "attachment" => false,
            _ => return Err(unsupported()),
        };
        out.push(ComposeAttachment {
            blob_id: blob.to_owned(),
            name,
            mime: mime.to_owned(),
            cid,
            inline,
        });
    }
    Ok(out)
}

/// Reconstruction gate. `Err(mail.unsupported_draft)` means the native shape cannot be
/// reproduced in the simple form, so the draft must not be offered for editing.
pub(crate) fn restore(value: &Value) -> AppResult<DraftBodies> {
    let root = value
        .get("bodyStructure")
        .filter(|root| root.is_object())
        .ok_or_else(unsupported)?;
    let mut leaves = Vec::new();
    collect_leaves(root, &mut leaves)?;
    let mut physical_ids = BTreeSet::new();
    for leaf in &leaves {
        let id = leaf["partId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(unsupported)?;
        if !physical_ids.insert(id) {
            return Err(unsupported());
        }
    }
    let projected_attachments = attachment_parts(value)?;
    let attachment_ids = projected_attachments
        .iter()
        .map(|part| part["partId"].as_str().ok_or_else(unsupported))
        .collect::<AppResult<BTreeSet<_>>>()?;
    let mut covered_parts = BTreeSet::new();
    for key in ["textBody", "htmlBody", "attachments"] {
        let mut projected_ids = BTreeSet::new();
        for part in value[key].as_array().into_iter().flatten() {
            let id = part["partId"].as_str().ok_or_else(unsupported)?;
            if !projected_ids.insert(id) || !leaves.iter().any(|leaf| same_part(leaf, part)) {
                return Err(unsupported());
            }
            covered_parts.insert(id);
        }
    }
    let attachments = restore_attachment_parts(&projected_attachments)?;
    let mut text = None;
    let mut html = None;
    // RFC 8621 textBody/htmlBody are display preferences, not MIME-type promises.
    // Classify each covered physical leaf once, never coerce a projection alias.
    for leaf in leaves {
        let id = leaf["partId"].as_str().ok_or_else(unsupported)?;
        if !covered_parts.contains(id) {
            return Err(unsupported());
        }
        if attachment_ids.contains(id) {
            continue;
        }
        let alternative = match leaf["type"].as_str() {
            Some("text/plain") => &mut text,
            Some("text/html") => &mut html,
            _ => return Err(unsupported()),
        };
        if alternative.replace(body_value(value, leaf)?).is_some() {
            return Err(unsupported());
        }
    }
    let text = text.unwrap_or_default();
    if text
        .len()
        .saturating_add(html.as_deref().map_or(0, str::len))
        > BODY_BYTES_MAX
    {
        return Err(unsupported());
    }
    Ok(DraftBodies {
        text,
        html,
        attachments,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rich() -> Value {
        json!({
            "bodyStructure": {"partId": "0", "type": "multipart/mixed", "subParts": [
                {"partId": "text", "blobId": "b-text", "type": "text/plain"},
                {"partId": "html", "blobId": "b-html", "type": "text/html"},
                {"partId": "file", "blobId": "b-file", "name": "report.pdf", "type": "application/pdf", "disposition": "attachment"}
            ]},
            "textBody": [{"partId": "text", "blobId": "b-text", "type": "text/plain"}],
            "htmlBody": [{"partId": "html", "blobId": "b-html", "type": "text/html"}],
            "bodyValues": {
                "text": {"value": "Unicode: ☃", "isTruncated": false, "isEncodingProblem": false},
                "html": {"value": "<p>Unicode: ☃ <strong>bold</strong></p>", "isTruncated": false, "isEncodingProblem": false}
            },
            "attachments": [{"partId": "file", "blobId": "b-file", "name": "report.pdf", "type": "application/pdf", "disposition": "attachment"}]
        })
    }

    fn projected_plain() -> Value {
        let part = json!({"partId": "1", "blobId": "plain-blob", "type": "text/plain",
            "charset": "utf-8", "size": 65, "name": null, "cid": null, "disposition": null});
        json!({
            "bodyStructure": {"type": "multipart/mixed", "subParts": [part.clone()]},
            "textBody": [part.clone()], "htmlBody": [part],
            "bodyValues": {"1": {"value": "x".repeat(65), "isTruncated": false, "isEncodingProblem": false}},
            "attachments": []
        })
    }

    #[test]
    fn plain_leaf_in_both_native_projections_restores_once_without_html() {
        let bodies = restore(&projected_plain()).unwrap();
        assert_eq!(bodies.text, "x".repeat(65));
        assert!(bodies.html.is_none());
        assert!(bodies.attachments.is_empty());
        let compose: super::super::mime::Compose = serde_json::from_value(json!({
            "identity_id": "example", "subject": "Example", "text": bodies.text, "html": bodies.html,
            "reply_to_message": null, "forward_of_message": null
        })).unwrap();
        compose.validate(false).unwrap();
        let from = super::super::mime::ComposeAddress {
            name: None,
            email: "sender@example.org".into(),
        };
        let rewritten = compose.email("drafts", &from, true);
        assert_eq!(rewritten["textBody"][0]["type"], "text/plain");
        assert_eq!(rewritten["bodyValues"]["text"]["value"], "x".repeat(65));
        assert!(rewritten.get("htmlBody").is_none());
    }

    #[test]
    fn overlapping_projections_do_not_duplicate_distinct_physical_alternatives() {
        let mut value = rich();
        value["textBody"] = json!([
            value["bodyStructure"]["subParts"][0].clone(),
            value["bodyStructure"]["subParts"][1].clone()
        ]);
        value["htmlBody"] = value["textBody"].clone();
        let restored = restore(&value).unwrap();
        assert_eq!(restored.text, "Unicode: ☃");
        assert_eq!(
            restored.html.as_deref(),
            Some("<p>Unicode: ☃ <strong>bold</strong></p>")
        );
        assert_eq!(restored.attachments.len(), 1);

        let html = json!({"partId": "html", "blobId": "b-html", "type": "text/html"});
        let html_only = json!({"bodyStructure": html.clone(), "textBody": [html.clone()], "htmlBody": [html],
            "bodyValues": {"html": {"value": "<p>Only HTML</p>"}}, "attachments": []});
        let restored = restore(&html_only).unwrap();
        assert_eq!(restored.text.len(), 0);
        assert_eq!(restored.html.as_deref(), Some("<p>Only HTML</p>"));
    }

    #[test]
    fn projection_aliases_cannot_hide_mismatched_or_unrepresented_physical_leaves() {
        for field in [
            "partId",
            "blobId",
            "type",
            "charset",
            "name",
            "cid",
            "disposition",
            "size",
        ] {
            let mut malformed = projected_plain();
            malformed["htmlBody"][0][field] = json!("different");
            assert_eq!(
                restore(&malformed).unwrap_err().code(),
                "mail.unsupported_draft",
                "{field}"
            );
        }
        let mut missing_tree = projected_plain();
        missing_tree
            .as_object_mut()
            .unwrap()
            .remove("bodyStructure");
        assert!(restore(&missing_tree).is_err());

        let mut uncovered = projected_plain();
        uncovered["bodyStructure"]["subParts"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "partId": "unrepresented", "blobId": "plain-blob", "type": "text/calendar"
            }));
        assert!(restore(&uncovered).is_err());

        let mut duplicate_plain = projected_plain();
        let part = json!({"partId": "second", "blobId": "second-blob", "type": "text/plain"});
        duplicate_plain["bodyStructure"]["subParts"]
            .as_array_mut()
            .unwrap()
            .push(part.clone());
        duplicate_plain["htmlBody"]
            .as_array_mut()
            .unwrap()
            .push(part);
        duplicate_plain["bodyValues"]["second"] = json!({"value": "must not be dropped"});
        assert!(restore(&duplicate_plain).is_err());

        let mut duplicate_html = rich();
        let part = json!({"partId": "second", "blobId": "second-blob", "type": "text/html"});
        duplicate_html["bodyStructure"]["subParts"]
            .as_array_mut()
            .unwrap()
            .push(part.clone());
        duplicate_html["textBody"]
            .as_array_mut()
            .unwrap()
            .push(part);
        duplicate_html["bodyValues"]["second"] = json!({"value": "<p>must not be dropped</p>"});
        assert!(restore(&duplicate_html).is_err());

        let mut duplicate_id = projected_plain();
        let part = duplicate_id["bodyStructure"]["subParts"][0].clone();
        duplicate_id["bodyStructure"]["subParts"]
            .as_array_mut()
            .unwrap()
            .push(part);
        assert!(restore(&duplicate_id).is_err());

        let mut duplicate_projection = projected_plain();
        let part = duplicate_projection["textBody"][0].clone();
        duplicate_projection["textBody"]
            .as_array_mut()
            .unwrap()
            .push(part);
        assert!(restore(&duplicate_projection).is_err());
    }

    #[test]
    fn restores_one_plain_and_one_html_alternative_verbatim() {
        let bodies = restore(&rich()).unwrap();
        assert_eq!(bodies.text, "Unicode: ☃");
        assert_eq!(
            bodies.html.as_deref(),
            Some("<p>Unicode: ☃ <strong>bold</strong></p>")
        );
        assert_eq!(bodies.attachments.len(), 1);
        assert_eq!(bodies.attachments[0].blob_id, "b-file");
        assert_eq!(bodies.attachments[0].mime, "application/pdf");
        assert!(bodies.attachments[0].cid.is_none());
        assert!(!bodies.attachments[0].inline);
    }

    #[test]
    fn plain_and_empty_native_bodies_are_restorable() {
        let plain = json!({
            "bodyStructure": {"partId": "text", "blobId": "b-text", "type": "text/plain"},
            "textBody": [{"partId": "text", "blobId": "b-text", "type": "text/plain"}],
            "bodyValues": {"text": {"value": "hello"}},
            "attachments": []
        });
        let bodies = restore(&plain).unwrap();
        assert_eq!(bodies.text, "hello");
        assert!(bodies.html.is_none());

        let mut empty = plain;
        empty["bodyValues"]["text"]["value"] = json!("");
        let bodies = restore(&empty).unwrap();
        assert_eq!(bodies.text, "");
        assert!(bodies.html.is_none());
    }

    #[test]
    fn html_only_draft_restores_with_no_plain_fallback_invented() {
        let bodies = restore(&json!({
            "bodyStructure": {"partId": "html", "blobId": "b-html", "type": "text/html"},
            "textBody": [],
            "htmlBody": [{"partId": "html", "blobId": "b-html", "type": "text/html"}],
            "bodyValues": {"html": {"value": "<p>rich</p>"}},
            "attachments": []
        }))
        .unwrap();
        assert_eq!(bodies.text, "");
        assert_eq!(bodies.html.as_deref(), Some("<p>rich</p>"));
    }

    #[test]
    fn missing_truncated_or_encoding_problem_values_are_refused() {
        for body in [
            Value::Null,
            json!({"value": "x", "isTruncated": true}),
            json!({"value": "x", "isEncodingProblem": true}),
            json!({"value": 7}),
            json!({"value": "x", "isTruncated": "false"}),
            json!({"value": "x", "isEncodingProblem": 0}),
        ] {
            let mut broken = projected_plain();
            broken["bodyValues"]["1"] = body;
            let error = restore(&broken).unwrap_err();
            assert_eq!(error.code(), "mail.unsupported_draft", "{broken}");
        }
    }

    #[test]
    fn multiple_plain_parts_and_non_text_leaves_are_refused() {
        let two_plain = json!({
            "bodyStructure": {"type": "multipart/mixed", "subParts": [
                {"partId": "a", "blobId": "b-a", "type": "text/plain"},
                {"partId": "b", "blobId": "b-b", "type": "text/plain"}
            ]},
            "textBody": [
                {"partId": "a", "blobId": "b-a", "type": "text/plain"},
                {"partId": "b", "blobId": "b-b", "type": "text/plain"}
            ],
            "htmlBody": [],
            "bodyValues": {"a": {"value": "one"}, "b": {"value": "two"}},
            "attachments": []
        });
        assert!(restore(&two_plain).is_err());

        let calendar = json!({
            "bodyStructure": {"partId": "0", "type": "multipart/mixed", "subParts": [
                {"partId": "text", "blobId": "b-text", "type": "text/plain"},
                {"partId": "2", "blobId": "b-cal", "type": "text/calendar"}
            ]},
            "textBody": [{"partId": "text", "blobId": "b-text", "type": "text/plain"}],
            "htmlBody": [],
            "bodyValues": {"text": {"value": "invite"}},
            "attachments": []
        });
        assert!(restore(&calendar).is_err());
    }

    #[test]
    fn unsupported_multipart_containers_are_not_flattened_even_when_leaves_are_known() {
        for mime in [
            "multipart/signed",
            "MULTIPART/SIGNED",
            "multipart/encrypted",
            "multipart/digest",
            "multipart/parallel",
            "multipart/report",
        ] {
            let mut source = rich();
            source["bodyStructure"]["type"] = json!(mime);
            assert_eq!(
                restore(&source).unwrap_err().code(),
                "mail.unsupported_draft",
                "{mime}"
            );
        }
    }

    #[test]
    fn inline_cid_part_restores_with_its_metadata_verbatim() {
        let inline = json!({
            "bodyStructure": {"partId": "0", "type": "multipart/related", "subParts": [
                {"partId": "html", "blobId": "b-html", "type": "text/html"},
                {"partId": "1", "blobId": "b-img", "cid": "<pic@example.org>", "type": "image/png",
                 "disposition": "inline", "name": "logo.png"}
            ]},
            "textBody": [],
            "htmlBody": [{"partId": "html", "blobId": "b-html", "type": "text/html"}],
            "bodyValues": {"html": {"value": "<img src=\"cid:pic@example.org\">"}},
            "attachments": [{"partId": "1", "blobId": "b-img", "name": "logo.png", "type": "image/png",
             "cid": "<pic@example.org>", "disposition": "inline"}]
        });
        let bodies = restore(&inline).unwrap();
        assert_eq!(bodies.attachments.len(), 1);
        let part = &bodies.attachments[0];
        assert_eq!(part.blob_id, "b-img");
        assert_eq!(part.name.as_deref(), Some("logo.png"));
        assert_eq!(part.mime, "image/png");
        // Angle brackets are the wire form; the composer stores the bare id.
        assert_eq!(part.cid.as_deref(), Some("pic@example.org"));
        assert!(part.inline);
    }

    #[test]
    fn unnamed_native_inline_image_restores_without_inventing_a_filename() {
        let bodies = restore(&json!({
            "bodyStructure": {"type": "multipart/related", "subParts": [
                {"partId": "html", "blobId": "b-html", "type": "text/html"},
                {"partId": "1", "blobId": "b-img", "type": "image/png", "cid": "pic@example.org", "disposition": "inline"}
            ]},
            "htmlBody": [{"partId": "html", "blobId": "b-html", "type": "text/html"}],
            "bodyValues": {"html": {"value": "<p>Image</p><img src=\"cid:pic@example.org\">"}},
            "attachments": [{"partId": "1", "blobId": "b-img", "type": "image/png",
                "cid": "pic@example.org", "disposition": "inline"}]
        }))
        .expect("the native schema supports inline images without filenames");
        assert_eq!(
            serde_json::to_value(&bodies.attachments[0]).unwrap()["name"],
            Value::Null
        );
        assert_eq!(
            bodies.attachments[0].cid.as_deref(),
            Some("pic@example.org")
        );
        assert!(bodies.attachments[0].inline);
    }

    fn projected_inline() -> Value {
        let mut source = rich();
        let image = json!({"partId": "image", "blobId": "owned-image", "name": null,
            "type": "image/png", "disposition": "inline", "cid": "pic@example.org"});
        source["textBody"]
            .as_array_mut()
            .unwrap()
            .push(image.clone());
        source["htmlBody"]
            .as_array_mut()
            .unwrap()
            .push(image.clone());
        source["bodyStructure"]["subParts"]
            .as_array_mut()
            .unwrap()
            .push(image);
        source
    }

    #[test]
    fn native_inline_attachment_in_both_body_projections_is_preserved_once() {
        let mut source = projected_inline();
        let restored =
            restore(&source).expect("native inline parts also appear in textBody/htmlBody");
        assert_eq!(restored.text, "Unicode: ☃");
        assert_eq!(
            restored.html.as_deref(),
            Some("<p>Unicode: ☃ <strong>bold</strong></p>")
        );
        assert_eq!(restored.attachments.len(), 2);
        assert_eq!(restored.attachments[1].name, None);
        assert_eq!(
            restored.attachments[1].cid.as_deref(),
            Some("pic@example.org")
        );

        // An overlapping blob alone is not proof that the projected part is the
        // same represented attachment; a metadata mismatch must remain a refusal.
        source["htmlBody"][1]["cid"] = json!("different@example.org");
        assert_eq!(
            restore(&source).unwrap_err().code(),
            "mail.unsupported_draft"
        );
    }

    #[test]
    fn native_inline_attachment_readback_preserves_parts_and_rejects_ambiguous_aliases() {
        let mut source = projected_inline();
        let parts = restore_attachments(&source).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1].blob_id, "owned-image");
        assert_eq!(parts[1].cid.as_deref(), Some("pic@example.org"));
        assert!(parts[1].inline);

        source["htmlBody"][1]["name"] = json!("changed.png");
        assert!(restore_attachments(&source).is_err());
        source = projected_inline();
        let duplicate = source["textBody"][1].clone();
        source["textBody"].as_array_mut().unwrap().push(duplicate);
        assert!(restore_attachments(&source).is_err());
    }

    #[test]
    fn native_inline_attachment_limit_counts_physical_parts_not_aliases() {
        let mut source = rich();
        for i in 0..20 {
            let part = json!({"partId":format!("inline-{i}"), "blobId":format!("blob-{i}"),
                "type":"image/png", "disposition":"inline", "cid":format!("part-{i}@example.org")});
            for key in ["textBody", "htmlBody"] {
                source[key].as_array_mut().unwrap().push(part.clone());
            }
            if i == 18 {
                assert_eq!(restore_attachments(&source).unwrap().len(), 20);
            }
        }
        assert!(restore_attachments(&source).is_err());
    }

    #[test]
    fn native_inline_text_leaf_stays_in_the_body() {
        let mut source = projected_plain();
        source["bodyStructure"]["subParts"][0]["disposition"] = json!("inline");
        source["textBody"][0]["disposition"] = json!("inline");
        source["htmlBody"][0]["disposition"] = json!("inline");
        let restored = restore(&source).unwrap();
        assert_eq!(restored.text, "x".repeat(65));
        assert_eq!(restored.attachments.len(), 0);
    }

    #[test]
    fn content_location_cannot_be_lost_during_restoration_or_rebinding() {
        let mut inline = projected_inline();
        inline["bodyValues"]["html"]["value"] = json!("<img src=\"logo.png\">");
        inline["bodyStructure"]["subParts"][3]["location"] = json!("logo.png");
        inline["textBody"][1]["location"] = json!("logo.png");
        inline["htmlBody"][1]["location"] = json!("logo.png");

        let mut regular = rich();
        regular["bodyStructure"]["subParts"][2]["location"] = json!("report.pdf");
        regular["attachments"][0]["location"] = json!("report.pdf");
        for source in [inline, regular] {
            assert_eq!(
                restore(&source).unwrap_err().code(),
                "mail.unsupported_draft"
            );
            assert!(restore_attachments(&source).is_err());
        }
    }

    #[test]
    fn attachment_with_injected_duplicate_or_missing_metadata_is_refused() {
        let base = |attachments: Value| {
            json!({
                "textBody": [{"partId": "text", "blobId": "b-text", "type": "text/plain"}],
                "htmlBody": [],
                "bodyValues": {"text": {"value": "hi"}},
                "attachments": attachments
            })
        };
        // A `cid` carrying a header break, an invalid name, no MIME, a duplicate blob and a
        // duplicate Content-ID are all shapes this composer cannot write back.
        for broken in [
            base(
                json!([{"blobId": "b-img", "name": "x.png", "type": "image/png", "cid": "pic@example.org\r\nBcc: bad@example.org"}]),
            ),
            base(json!([{"blobId": "b-img", "type": "image/png", "name": ""}])),
            base(json!([{"blobId": "b-img", "name": "x.png"}])),
            base(
                json!([{"blobId": "b-img", "name": "x.png", "type": "image/png", "cid": "<<pic@example.org>>"}]),
            ),
            base(json!([{"blobId": "b-img", "name": "x.png", "type": "image/png", "cid": 7}])),
            base(
                json!([{"blobId": "b-img", "name": "x.png", "type": "image/png", "disposition": "other"}]),
            ),
            base(json!([
                {"blobId": "b-img", "name": "a.png", "type": "image/png", "cid": "pic@example.org"},
                {"blobId": "b-img", "name": "b.png", "type": "image/png"}
            ])),
            base(json!([
                {"blobId": "b-a", "name": "a.png", "type": "image/png", "cid": "pic@example.org"},
                {"blobId": "b-b", "name": "b.png", "type": "image/png", "cid": "pic@example.org"}
            ])),
        ] {
            let error = restore_attachments(&broken).unwrap_err();
            assert_eq!(error.code(), "mail.unsupported_draft", "{broken}");
        }
    }

    #[test]
    fn regular_attachment_with_content_id_keeps_cid_but_stays_an_attachment() {
        let bodies = restore(&json!({
            "bodyStructure": {"type": "multipart/mixed", "subParts": [
                {"partId": "text", "blobId": "b-text", "type": "text/plain"},
                {"partId": "file", "blobId": "b-file", "name": "report.pdf", "type": "application/pdf", "cid": "report@example.org", "disposition": "attachment"}
            ]},
            "textBody": [{"partId": "text", "blobId": "b-text", "type": "text/plain"}],
            "htmlBody": [],
            "bodyValues": {"text": {"value": "hi"}},
            "attachments": [{"partId": "file", "blobId": "b-file", "name": "report.pdf", "type": "application/pdf",
                "cid": "report@example.org", "disposition": "attachment"}]
        }))
        .unwrap();
        assert_eq!(bodies.attachments.len(), 1);
        assert_eq!(
            bodies.attachments[0].cid.as_deref(),
            Some("report@example.org")
        );
        assert!(!bodies.attachments[0].inline);
    }

    #[test]
    fn combined_body_larger_than_the_write_bound_is_refused() {
        let big = "x".repeat(BODY_BYTES_MAX);
        let mut value = rich();
        value["bodyValues"]["text"]["value"] = json!(big);
        assert!(restore(&value).is_err());
    }
}
