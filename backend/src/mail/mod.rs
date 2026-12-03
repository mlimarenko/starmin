//! Personal mail domain. Every native lookup is confined by the bearer-bound account.

pub(crate) mod body;
pub(crate) mod mime;

use crate::error::{AppError, AppResult};
use crate::jmap::{MAIL, SUBMISSION, UserJmap};
use crate::routes::mail::{self, Addr, Message, MessageSummary};
use mime::{Compose, ComposeAddress, ComposeAttachment};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub(crate) struct PersonalSummary {
    #[serde(flatten)]
    pub(crate) summary: MessageSummary,
    pub(crate) thread_id: String,
    pub(crate) starred: bool,
    pub(crate) mailbox_ids: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct PersonalMessage {
    #[serde(flatten)]
    pub(crate) message: Message,
    pub(crate) thread_id: String,
    pub(crate) starred: bool,
    pub(crate) mailbox_ids: Vec<String>,
    /// Returned only to the owner, for native draft restoration.
    pub(crate) bcc: Vec<ComposeAddress>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct MailIdentity {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) email: String,
    pub(crate) may_delete: bool,
}

/// Calendar consumers must resolve this through `owned_part`, never accept a blob alone.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct InvitationPart {
    pub(crate) message_id: String,
    pub(crate) blob_id: String,
    pub(crate) part_id: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) mime: String,
    pub(crate) size: u64,
}

pub(crate) fn object_id(value: &str) -> AppResult<()> {
    if value.is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        return Err(AppError::invalid(
            "mail.invalid_id",
            "Invalid mail object identifier",
        ));
    }
    Ok(())
}

pub(crate) fn list(out: &Value) -> AppResult<&Vec<Value>> {
    out["list"]
        .as_array()
        .ok_or_else(|| AppError::upstream("Native mail list is missing"))
}

pub(crate) async fn get(
    jmap: &UserJmap,
    method: &str,
    id: &str,
    properties: &[&str],
) -> AppResult<Value> {
    fetch(jmap, method, id, properties, None).await
}

/// Draft restoration reads bodies through this bounded variant. `maxBodyValueBytes`
/// caps every body value; the restoration gate then refuses a value the server flagged
/// as truncated or encoding-problem, so a bounded read can never lose draft content.
pub(crate) async fn bounded_message(jmap: &UserJmap, id: &str, max: u64) -> AppResult<Value> {
    fetch(jmap, "Email/get", id, &message_properties(), Some(max)).await
}

async fn fetch(
    jmap: &UserJmap,
    method: &str,
    id: &str,
    properties: &[&str],
    max_body_value_bytes: Option<u64>,
) -> AppResult<Value> {
    object_id(id)?;
    let mut args = json!({"ids": [id], "properties": properties,
        "fetchTextBodyValues": true, "fetchHTMLBodyValues": true});
    if let Some(max) = max_body_value_bytes {
        args["maxBodyValueBytes"] = json!(max);
    }
    let out = jmap.call(MAIL, method, args).await?;
    let mut object = list(&out)?
        .iter()
        .find(|item| item["id"] == id)
        .cloned()
        .ok_or(AppError::NotFound("mail object"))?;
    object["_native_state"] = json!(
        out["state"]
            .as_str()
            .ok_or_else(|| AppError::upstream("Native mail state is missing"))?
    );
    Ok(object)
}

pub(crate) fn message_properties() -> Vec<&'static str> {
    let mut properties = mail::MESSAGE_PROPERTIES.to_vec();
    properties.extend([
        "threadId",
        "mailboxIds",
        "bcc",
        "messageId",
        "references",
        "inReplyTo",
        "bodyStructure",
    ]);
    properties
}

pub(crate) async fn native_message(jmap: &UserJmap, id: &str) -> AppResult<Value> {
    get(jmap, "Email/get", id, &message_properties()).await
}

fn mailbox_ids(value: &Value) -> Vec<String> {
    value["mailboxIds"]
        .as_object()
        .into_iter()
        .flat_map(|map| map.keys().cloned())
        .collect()
}

pub(crate) fn summary(value: &Value) -> PersonalSummary {
    PersonalSummary {
        summary: mail::summary(value),
        thread_id: value["threadId"].as_str().unwrap_or_default().into(),
        starred: value["keywords"]["$flagged"] == true,
        mailbox_ids: mailbox_ids(value),
    }
}

fn all_parts<'a>(value: &'a Value, parts: &mut Vec<&'a Value>) {
    if value["blobId"].is_string() {
        parts.push(value);
    }
    for part in value["subParts"].as_array().into_iter().flatten() {
        all_parts(part, parts);
    }
}

fn message_parts(value: &Value) -> Vec<&Value> {
    let mut parts = Vec::new();
    all_parts(&value["bodyStructure"], &mut parts);
    for key in ["attachments", "textBody", "htmlBody"] {
        for part in value[key].as_array().into_iter().flatten() {
            all_parts(part, &mut parts);
        }
    }
    parts
}

/// The part of an owned native message that exactly matches a compose attachment:
/// same blob, name, MIME type and Content-ID. Disposition stays exact except that an
/// explicit plain-text conversion may turn an inline image into a file attachment.
/// Nothing is matched by content hash or name alone.
pub(crate) fn matching_part<'a>(
    value: &'a Value,
    file: &ComposeAttachment,
    plain_conversion: bool,
) -> Option<&'a Value> {
    message_parts(value).into_iter().find(|part| {
        part["blobId"].as_str() == Some(file.blob_id.as_str())
            && match part.get("name") {
                None | Some(Value::Null) => file.name.is_none(),
                Some(Value::String(name)) => file.name.as_deref() == Some(name.as_str()),
                _ => false,
            }
            && part["type"].as_str() == Some(file.mime.as_str())
            && match part.get("cid") {
                None | Some(Value::Null) => file.cid.is_none(),
                Some(Value::String(raw)) => {
                    mime::bare_cid(raw).is_some_and(|cid| file.cid.as_deref() == Some(cid))
                }
                _ => false,
            }
            && ((part["disposition"].as_str() == Some("inline")) == file.inline
                || (plain_conversion && !file.inline && part["disposition"] == "inline"))
    })
}

pub(crate) fn raster(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

pub(crate) fn detail(value: &Value, remote: bool) -> PersonalMessage {
    let mut message = mail::message_detail(value);
    let encode = |id: &str| url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>();
    let mut inline = BTreeMap::new();
    for part in message_parts(value) {
        if let (Some(cid), Some(blob), Some(mime)) = (
            part["cid"].as_str(),
            part["blobId"].as_str(),
            part["type"].as_str(),
        ) && raster(mime)
        {
            inline.insert(
                cid.trim_matches(['<', '>']).to_owned(),
                format!(
                    "/api/v1/mail/messages/{}/parts/{}",
                    encode(&message.summary.id),
                    encode(blob)
                ),
            );
        }
    }
    if let Some(parts) = value["htmlBody"].as_array()
        && let Some(part_id) = parts
            .iter()
            .find(|part| part["type"] == "text/html")
            .and_then(|part| part["partId"].as_str())
        && let Some(html) = value["bodyValues"][part_id]["value"].as_str()
    {
        message.html_body = Some(crate::html::sanitize_mail_html(html, &inline, remote));
    }
    PersonalMessage {
        message,
        thread_id: value["threadId"].as_str().unwrap_or_default().into(),
        starred: value["keywords"]["$flagged"] == true,
        mailbox_ids: mailbox_ids(value),
        bcc: serde_json::from_value(value["bcc"].clone()).unwrap_or_default(),
    }
}

pub(crate) fn resolve_part(value: &Value, blob: &str) -> AppResult<InvitationPart> {
    let part = message_parts(value)
        .into_iter()
        .find(|part| part["blobId"] == blob)
        .ok_or(AppError::NotFound("message part"))?;
    Ok(InvitationPart {
        message_id: value["id"].as_str().unwrap_or_default().into(),
        blob_id: blob.into(),
        part_id: part["partId"].as_str().map(str::to_owned),
        name: part["name"].as_str().map(str::to_owned),
        mime: part["type"]
            .as_str()
            .unwrap_or("application/octet-stream")
            .into(),
        size: part["size"].as_u64().unwrap_or(0),
    })
}

pub(crate) async fn owned_part(
    jmap: &UserJmap,
    message_id: &str,
    blob_id: &str,
) -> AppResult<InvitationPart> {
    object_id(blob_id)?;
    resolve_part(&native_message(jmap, message_id).await?, blob_id)
}

pub(crate) async fn identities(jmap: &UserJmap) -> AppResult<Vec<MailIdentity>> {
    let out = jmap
        .call(SUBMISSION, "Identity/get", json!({"ids": null}))
        .await?;
    list(&out)?
        .iter()
        .map(|identity| {
            let email = identity["email"]
                .as_str()
                .filter(|email| mime::validate_address(email))
                .ok_or_else(|| AppError::upstream("Invalid native sending identity"))?;
            Ok(MailIdentity {
                id: identity["id"].as_str().unwrap_or_default().into(),
                name: identity["name"].as_str().unwrap_or_default().into(),
                email: email.into(),
                may_delete: identity["mayDelete"] == true,
            })
        })
        .collect()
}

pub(crate) async fn compose_email(
    jmap: &UserJmap,
    compose: &Compose,
    mailbox: &str,
    draft: bool,
) -> AppResult<(Value, String)> {
    compose.validate(!draft)?;
    let identity = identities(jmap)
        .await?
        .into_iter()
        .find(|identity| identity.id == compose.identity_id)
        .ok_or(AppError::NotFound("identity"))?;
    let from = ComposeAddress {
        name: Some(identity.name),
        email: identity.email,
    };
    let mut email = compose.email(mailbox, &from, draft);
    if let Some(source) = &compose.reply_to_message {
        let source = native_message(jmap, source).await?;
        if let Some(ids) = source["messageId"].as_array() {
            email["inReplyTo"] = json!(ids);
            let mut references = source["references"].as_array().cloned().unwrap_or_default();
            references.extend(ids.iter().cloned());
            email["references"] = json!(references);
        }
    }
    Ok((email, from.email))
}

pub(crate) fn created_id(out: &Value) -> AppResult<String> {
    out["created"]["message"]["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| AppError::upstream("Native mail create was not confirmed"))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SubmissionOutcome {
    Queued(String),
    InitialFinal(String),
    Unconfirmed(String),
    RejectedBeforeQueue,
    Ambiguous,
}

/// The transport already binds method, call tag and account; independently reject
/// inconsistent set bodies. Release is limited to Stalwart 0.16.24's MAIL FROM
/// rejection, which precedes `queue_message`. A created object's initial `pending`
/// proves queue admission; initial `final` requires bound recipient readback. A later
/// final state alone cannot establish whether the message previously entered the queue.
pub(crate) fn submission_outcome(out: &Value, account: &str, email: &str) -> SubmissionOutcome {
    if object_id(account).is_err() || object_id(email).is_err() {
        return SubmissionOutcome::Ambiguous;
    }
    let Some(object) = out.as_object() else {
        return SubmissionOutcome::Ambiguous;
    };
    let allowed = [
        "accountId",
        "oldState",
        "newState",
        "created",
        "notCreated",
        "updated",
        "notUpdated",
        "destroyed",
        "notDestroyed",
    ];
    if out["accountId"] != account
        || object.keys().any(|key| !allowed.contains(&key.as_str()))
        || ["oldState", "newState"]
            .iter()
            .any(|key| out.get(key).is_some_and(|value| !value.is_string()))
    {
        return SubmissionOutcome::Ambiguous;
    }
    for key in ["updated", "notUpdated", "notDestroyed"] {
        if out.get(key).is_some_and(|value| {
            !value.is_null() && !value.as_object().is_some_and(serde_json::Map::is_empty)
        }) {
            return SubmissionOutcome::Ambiguous;
        }
    }
    if out
        .get("destroyed")
        .is_some_and(|value| !value.is_null() && !value.as_array().is_some_and(Vec::is_empty))
    {
        return SubmissionOutcome::Ambiguous;
    }
    // Missing/null/empty maps are native no-results, never evidence of failure.
    let result = |key: &str| -> Option<Option<&Value>> {
        match out.get(key) {
            None | Some(Value::Null) => Some(None),
            Some(Value::Object(map)) if map.is_empty() => Some(None),
            Some(Value::Object(map)) if map.len() == 1 => map.get("message").map(Some),
            _ => None,
        }
    };
    match (result("created"), result("notCreated")) {
        (Some(Some(created)), Some(None)) => {
            let Some(map) = created.as_object() else {
                return SubmissionOutcome::Ambiguous;
            };
            let Some(id) = created["id"].as_str().filter(|id| object_id(id).is_ok()) else {
                return SubmissionOutcome::Ambiguous;
            };
            if created.get("emailId").is_some_and(|value| value != email) {
                return SubmissionOutcome::Ambiguous;
            }
            if map
                .keys()
                .any(|key| !["id", "sendAt", "undoStatus", "emailId"].contains(&key.as_str()))
                || created.get("sendAt").is_some_and(|value| {
                    value
                        .as_str()
                        .is_none_or(|date| chrono::DateTime::parse_from_rfc3339(date).is_err())
                })
                || created.get("undoStatus").is_some_and(|value| {
                    !matches!(value.as_str(), Some("pending" | "final" | "canceled"))
                })
            {
                return SubmissionOutcome::Unconfirmed(id.into());
            }
            match created["undoStatus"].as_str() {
                Some("pending") => SubmissionOutcome::Queued(id.into()),
                Some("final") => SubmissionOutcome::InitialFinal(id.into()),
                _ => SubmissionOutcome::Unconfirmed(id.into()),
            }
        }
        (Some(None), Some(Some(rejected))) => {
            if rejected.as_object().is_some_and(|map| {
                map.keys()
                    .all(|key| matches!(key.as_str(), "type" | "description"))
            }) && rejected["type"] == "forbiddenMailFrom"
                && rejected.get("description").is_none_or(Value::is_string)
            {
                SubmissionOutcome::RejectedBeforeQueue
            } else {
                SubmissionOutcome::Ambiguous
            }
        }
        _ => SubmissionOutcome::Ambiguous,
    }
}

/// Only used after an *initial* final response from this exact set dispatch.
/// Validate complete envelope coverage, including Bcc, before releasing its draft.
pub(crate) fn final_submission_rejected(
    out: &Value,
    account: &str,
    submission: &str,
    email: &str,
    envelope: &Value,
) -> bool {
    let Some(object) = out.as_object() else {
        return false;
    };
    if out["accountId"] != account
        || object
            .keys()
            .any(|key| !["accountId", "state", "list", "notFound"].contains(&key.as_str()))
        || !out["state"].is_string()
        || out
            .get("notFound")
            .is_some_and(|ids| ids.as_array().is_none_or(|ids| !ids.is_empty()))
    {
        return false;
    }
    let Some(list) = out["list"].as_array().filter(|list| list.len() == 1) else {
        return false;
    };
    let result = &list[0];
    let Some(fields) = result.as_object() else {
        return false;
    };
    if result["id"] != submission
        || result["emailId"] != email
        || result["undoStatus"] != "final"
        || fields
            .keys()
            .any(|key| !["id", "emailId", "undoStatus", "deliveryStatus"].contains(&key.as_str()))
    {
        return false;
    }
    let Some(recipients) = envelope["rcptTo"]
        .as_array()
        .filter(|recipients| !recipients.is_empty())
    else {
        return false;
    };
    let Some(statuses) = result["deliveryStatus"].as_object() else {
        return false;
    };
    let mut expected = std::collections::BTreeSet::new();
    for recipient in recipients {
        let Some(address) = recipient["email"]
            .as_str()
            .filter(|address| mime::validate_address(address))
        else {
            return false;
        };
        if !expected.insert(address.to_ascii_lowercase()) {
            return false;
        }
    }
    let mut actual = std::collections::BTreeSet::new();
    for (address, status) in statuses {
        if !mime::validate_address(address) || !actual.insert(address.to_ascii_lowercase()) {
            return false;
        }
        let Some(fields) = status.as_object() else {
            return false;
        };
        let Some(reply) = status["smtpReply"].as_str() else {
            return false;
        };
        let bytes = reply.as_bytes();
        if status["delivered"] != "no"
            || status["displayed"] != "unknown"
            || fields
                .keys()
                .any(|key| !["delivered", "smtpReply", "displayed"].contains(&key.as_str()))
            || bytes.len() < 4
            || !matches!(bytes[0], b'4' | b'5')
            || !bytes[1..3].iter().all(u8::is_ascii_digit)
            || !matches!(bytes[3], b' ' | b'-')
        {
            return false;
        }
    }
    expected == actual
}

pub(crate) fn set_confirmed(out: &Value, key: &str, id: &str) -> AppResult<()> {
    let confirmed = if key == "destroyed" {
        out[key]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|value| value == id))
    } else {
        out[key].as_object().is_some_and(|map| map.contains_key(id))
    };
    if !confirmed {
        return Err(AppError::upstream("Native mail mutation was not confirmed"));
    }
    Ok(())
}

pub(crate) fn address(value: &Addr) -> ComposeAddress {
    ComposeAddress {
        name: value.name.clone(),
        email: value.email.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initial_final_submission_is_not_queue_confirmation() {
        let native = json!({"accountId": "own", "created": {"message": {"id": "submission", "undoStatus": "final"}}});
        assert_eq!(
            submission_outcome(&native, "own", "email"),
            SubmissionOutcome::InitialFinal("submission".into())
        );
    }
    fn final_readback() -> Value {
        json!({"accountId": "own", "state": "s1", "notFound": [], "list": [{
            "id": "submission", "emailId": "email", "undoStatus": "final", "deliveryStatus": {
                "To@example.org": {"delivered": "no", "smtpReply": "550 5.1.1 Unknown recipient", "displayed": "unknown"},
                "blind@example.org": {"delivered": "no", "smtpReply": "450 4.1.1 Try later", "displayed": "unknown"}
            }
        }]})
    }

    #[test]
    fn final_readback_requires_complete_bound_rejected_envelope() {
        let envelope =
            json!({"rcptTo": [{"email": "to@example.org"}, {"email": "BLIND@example.org"}]});
        let valid = final_readback();
        assert!(final_submission_rejected(
            &valid,
            "own",
            "submission",
            "email",
            &envelope
        ));
        for (pointer, replacement) in [
            ("/accountId", json!("foreign")),
            ("/state", Value::Null),
            ("/notFound", json!(["submission"])),
            ("/list/0/id", json!("foreign")),
            ("/list/0/emailId", json!("foreign")),
            ("/list/0/undoStatus", json!("pending")),
            ("/list/0/undoStatus", json!("canceled")),
            ("/list/0/deliveryStatus", json!({})),
            (
                "/list/0/deliveryStatus/blind@example.org/delivered",
                json!("unknown"),
            ),
            (
                "/list/0/deliveryStatus/blind@example.org/delivered",
                json!("yes"),
            ),
            (
                "/list/0/deliveryStatus/blind@example.org/smtpReply",
                json!("250 2.1.5 Queued"),
            ),
            (
                "/list/0/deliveryStatus/blind@example.org/smtpReply",
                json!(42),
            ),
        ] {
            let mut invalid = valid.clone();
            *invalid.pointer_mut(pointer).unwrap() = replacement;
            assert!(
                !final_submission_rejected(&invalid, "own", "submission", "email", &envelope),
                "{pointer}"
            );
        }
        for addresses in [
            vec!["To@example.org"],
            vec!["To@example.org", "blind@example.org", "extra@example.org"],
            vec!["To@example.org", "blind@example.org", "BLIND@example.org"],
        ] {
            let mut invalid = valid.clone();
            let status = invalid["list"][0]["deliveryStatus"]["To@example.org"].clone();
            invalid["list"][0]["deliveryStatus"] = Value::Object(
                addresses
                    .into_iter()
                    .map(|address| (address.into(), status.clone()))
                    .collect(),
            );
            assert!(!final_submission_rejected(
                &invalid,
                "own",
                "submission",
                "email",
                &envelope
            ));
        }
        let mut invalid = valid.clone();
        let duplicate = invalid["list"][0].clone();
        invalid["list"].as_array_mut().unwrap().push(duplicate);
        assert!(!final_submission_rejected(
            &invalid,
            "own",
            "submission",
            "email",
            &envelope
        ));
    }

    #[test]
    fn final_rejection_requires_native_unknown_displayed_state() {
        let envelope =
            json!({"rcptTo": [{"email": "to@example.org"}, {"email": "blind@example.org"}]});
        let valid = final_readback();
        assert!(final_submission_rejected(
            &valid,
            "own",
            "submission",
            "email",
            &envelope
        ));
        for displayed in [
            json!("yes"),
            json!(false),
            json!(true),
            Value::Null,
            json!("invalid"),
            json!(0),
        ] {
            let mut invalid = valid.clone();
            invalid["list"][0]["deliveryStatus"]["blind@example.org"]["displayed"] = displayed;
            assert!(!final_submission_rejected(
                &invalid,
                "own",
                "submission",
                "email",
                &envelope
            ));
        }
        let mut missing = valid;
        missing["list"][0]["deliveryStatus"]["blind@example.org"]
            .as_object_mut()
            .unwrap()
            .remove("displayed");
        assert!(!final_submission_rejected(
            &missing,
            "own",
            "submission",
            "email",
            &envelope
        ));
    }

    #[test]
    fn only_initial_pending_created_state_confirms_queue_admission() {
        for (state, expected) in [
            (
                json!("pending"),
                SubmissionOutcome::Queued("submission".into()),
            ),
            (
                json!("final"),
                SubmissionOutcome::InitialFinal("submission".into()),
            ),
            (
                json!("canceled"),
                SubmissionOutcome::Unconfirmed("submission".into()),
            ),
        ] {
            let native = json!({"accountId": "own", "created": {"message": {"id": "submission", "undoStatus": state}}});
            assert_eq!(submission_outcome(&native, "own", "email"), expected);
        }
        assert_eq!(
            submission_outcome(
                &json!({"accountId": "own", "created": {"message": {"id": "submission"}}}),
                "own",
                "email"
            ),
            SubmissionOutcome::Unconfirmed("submission".into())
        );
    }
    #[test]
    fn submission_classifies_only_source_proven_prequeue_rejection() {
        let native =
            json!({"accountId": "own", "notCreated": {"message": {"type": "forbiddenMailFrom"}}});
        assert_eq!(
            submission_outcome(&native, "own", "email"),
            SubmissionOutcome::RejectedBeforeQueue
        );
        let created = json!({"accountId": "own", "created": {"message": {"id": "submission", "emailId": "email", "undoStatus": "pending"}}});
        assert_eq!(
            submission_outcome(&created, "own", "email"),
            SubmissionOutcome::Queued("submission".into())
        );
        assert_eq!(
            submission_outcome(&created, "own", "foreign-email"),
            SubmissionOutcome::Ambiguous
        );
        assert_eq!(
            submission_outcome(&native, "foreign-account", "email"),
            SubmissionOutcome::Ambiguous
        );
        for kind in [
            "serverFail",
            "forbiddenToSend",
            "invalidEmail",
            "invalidProperties",
            "unknown",
        ] {
            let native = json!({"accountId": "own", "notCreated": {"message": {"type": kind}}});
            assert_eq!(
                submission_outcome(&native, "own", "email"),
                SubmissionOutcome::Ambiguous,
                "{kind}"
            );
        }
    }

    #[test]
    fn submission_rejects_malformed_and_contradictory_native_results() {
        for native in [
            json!({"accountId": "own"}),
            json!({"accountId": "own", "notCreated": {"other": {"type": "forbiddenMailFrom"}}}),
            json!({"accountId": "own", "notCreated": {"message": {"type": "forbiddenMailFrom"}, "other": {"type": "forbiddenMailFrom"}}}),
            json!({"accountId": "own", "created": "malformed", "notCreated": {"message": {"type": "forbiddenMailFrom"}}}),
            json!({"accountId": "own", "created": {"message": {"id": "submission"}}, "notCreated": {"message": {"type": "forbiddenMailFrom"}}}),
            json!({"accountId": "own", "created": {"message": {"id": ""}}}),
            json!({"accountId": "own", "created": {"message": {"id": "submission", "sendAt": []}}}),
            json!({"accountId": "own", "created": {"message": {"id": "submission", "undoStatus": 1}}}),
            json!({"accountId": "own", "notCreated": {"message": {"type": "forbiddenMailFrom", "description": []}}}),
            json!({"accountId": "own", "notCreated": {"message": {"type": "forbiddenMailFrom"}}, "updated": {"other": null}}),
        ] {
            assert!(
                matches!(
                    submission_outcome(&native, "own", "email"),
                    SubmissionOutcome::Ambiguous | SubmissionOutcome::Unconfirmed(_)
                ),
                "{native}"
            );
        }
    }
    #[test]
    fn resource_resolution_never_accepts_foreign_blob_or_nested_executable_image() {
        let value = json!({"id": "own", "bodyStructure": {"type": "multipart/mixed", "subParts": [
            {"blobId": "calendar", "partId": "2", "type": "text/calendar", "size": 123},
            {"blobId": "svg", "cid": "x", "type": "image/svg+xml"}]}});
        assert!(resolve_part(&value, "foreign").is_err());
        assert_eq!(
            resolve_part(&value, "calendar").unwrap().mime,
            "text/calendar"
        );
        assert!(!raster("image/svg+xml"));
    }
    #[test]
    fn attachment_binding_requires_the_exact_owned_part_identity() {
        let value = json!({"id": "own", "bodyStructure": {"type": "multipart/related", "subParts": [
            {"blobId": "b-file", "partId": "2", "name": "report.pdf", "type": "application/pdf", "disposition": "attachment", "size": 10},
            {"blobId": "b-img", "partId": "3", "name": "logo.png", "type": "image/png", "cid": "<pic@example.org>", "disposition": "inline", "size": 12}
        ]}});
        let file = |blob: &str, name: &str, mime: &str, cid: Option<&str>, inline: bool| {
            ComposeAttachment {
                blob_id: blob.into(),
                name: Some(name.into()),
                mime: mime.into(),
                cid: cid.map(str::to_owned),
                inline,
            }
        };
        assert!(
            matching_part(
                &value,
                &file("b-file", "report.pdf", "application/pdf", None, false),
                false
            )
            .is_some()
        );
        assert!(
            matching_part(
                &value,
                &file(
                    "b-img",
                    "logo.png",
                    "image/png",
                    Some("pic@example.org"),
                    true
                ),
                false,
            )
            .is_some()
        );
        // A foreign blob, a different name or MIME, a dropped cid or a changed
        // disposition never bind to the owned part.
        for foreign in [
            file("foreign", "report.pdf", "application/pdf", None, false),
            file("b-file", "other.pdf", "application/pdf", None, false),
            file("b-file", "report.pdf", "text/plain", None, false),
            file("b-img", "logo.png", "image/png", None, true),
            file(
                "b-img",
                "logo.png",
                "image/png",
                Some("pic@example.org"),
                false,
            ),
            file("b-file", "report.pdf", "application/pdf", None, true),
        ] {
            assert!(
                matching_part(&value, &foreign, false).is_none(),
                "{foreign:?}"
            );
        }
        let converted = file(
            "b-img",
            "logo.png",
            "image/png",
            Some("pic@example.org"),
            false,
        );
        assert!(matching_part(&value, &converted, true).is_some());
        assert!(matching_part(&value, &converted, false).is_none());
        let unnamed_source = json!({"attachments": [{"blobId": "unnamed", "type": "image/png", "cid": "pic@example.org", "disposition": "inline"}]});
        let unnamed = ComposeAttachment {
            blob_id: "unnamed".into(),
            name: None,
            mime: "image/png".into(),
            cid: Some("pic@example.org".into()),
            inline: true,
        };
        assert!(matching_part(&unnamed_source, &unnamed, false).is_some());
        let invented = ComposeAttachment {
            name: Some("invented.png".into()),
            ..unnamed.clone()
        };
        assert!(matching_part(&unnamed_source, &invented, false).is_none());
        assert!(matching_part(&json!({"attachments": [{"blobId": "unnamed", "type": "image/png", "name": 7, "cid": "pic@example.org", "disposition": "inline"}]}), &unnamed, false).is_none());
        assert!(
            matching_part(
                &value,
                &file(
                    "foreign",
                    "logo.png",
                    "image/png",
                    Some("pic@example.org"),
                    false
                ),
                true
            )
            .is_none()
        );
        assert!(
            matching_part(
                &value,
                &file("b-img", "logo.png", "image/png", None, false),
                true
            )
            .is_none()
        );
    }
    #[test]
    fn native_set_partial_failures_are_not_success() {
        assert!(
            set_confirmed(
                &json!({"notUpdated": {"m": {"type": "forbidden"}}}),
                "updated",
                "m"
            )
            .is_err()
        );
        set_confirmed(&json!({"updated": {"m": null}}), "updated", "m").unwrap();
        assert!(
            created_id(&json!({"notCreated": {"message": {"type": "invalidProperties"}}})).is_err()
        );
    }
}
