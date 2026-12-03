//! Mail viewer: folders, message list, message reading and downloads for one mailbox.
//!
//! Reads run on behalf of the mailbox through Stalwart impersonation and never mark mail
//! `$seen`. The cleanup submodule owns the separate `ManageMail` mutation workflow.
//! Content reads require `ReadMail`; folder metadata also permits cleanup operators.

mod cleanup;

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::HeaderValue;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::response::Response;
use axum::routing::get;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, Operator};
use crate::error::{AppError, AppResult};
use crate::html::sanitize_html;
use crate::page::{Page, default_per_page};
use crate::routes::accounts;
use crate::stalwart::{As, MAIL, UserSession};

/// Properties fetched for a message list row; deliberately excludes the bodies.
pub(crate) const SUMMARY_PROPERTIES: [&str; 9] = [
    "id",
    "subject",
    "from",
    "to",
    "receivedAt",
    "size",
    "keywords",
    "hasAttachment",
    "preview",
];

/// Properties fetched for a single message, including bodies and attachments.
pub(crate) const MESSAGE_PROPERTIES: [&str; 17] = [
    "id",
    "blobId",
    "subject",
    "from",
    "to",
    "cc",
    "replyTo",
    "receivedAt",
    "sentAt",
    "size",
    "keywords",
    "hasAttachment",
    "preview",
    "textBody",
    "htmlBody",
    "attachments",
    "bodyValues",
];

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/accounts/{id}/mailboxes", get(mailboxes))
        .route("/accounts/{id}/messages", get(messages))
        .route("/accounts/{id}/messages/{message_id}", get(message))
        .route("/accounts/{id}/messages/{message_id}/raw", get(raw))
        .route("/accounts/{id}/attachments/{blob_id}", get(attachment))
        .merge(cleanup::router())
}

#[derive(OpenApi)]
#[openapi(
    paths(mailboxes, messages, message, raw, attachment),
    nest((path = "/api/v1", api = cleanup::Api)),
    components(schemas(Folder, Addr, Attachment, MessageSummary, Message, Page<MessageSummary>))
)]
pub(crate) struct Api;

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Folder {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) parent_id: Option<String>,
    /// JMAP role such as `inbox` or `sent`, when Stalwart assigns one.
    pub(crate) role: Option<String>,
    pub(crate) total: u32,
    pub(crate) unread: u32,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Addr {
    pub(crate) name: Option<String>,
    pub(crate) email: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Attachment {
    pub(crate) blob_id: String,
    pub(crate) name: Option<String>,
    #[serde(rename = "type")]
    pub(crate) mime: String,
    pub(crate) size: u64,
    /// Referenced from the HTML body (`cid:`) rather than listed as a separate file.
    pub(crate) inline: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct MessageSummary {
    pub(crate) id: String,
    pub(crate) subject: Option<String>,
    pub(crate) from: Vec<Addr>,
    pub(crate) to: Vec<Addr>,
    pub(crate) received_at: DateTime<Utc>,
    pub(crate) size: u64,
    pub(crate) seen: bool,
    pub(crate) has_attachment: bool,
    pub(crate) preview: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Message {
    #[serde(flatten)]
    pub(crate) summary: MessageSummary,
    pub(crate) cc: Vec<Addr>,
    pub(crate) reply_to: Vec<Addr>,
    pub(crate) sent_at: Option<DateTime<Utc>>,
    pub(crate) text_body: Option<String>,
    /// Sanitized; see `crate::html`.
    pub(crate) html_body: Option<String>,
    pub(crate) attachments: Vec<Attachment>,
    /// Blob of the raw RFC 5322 message, downloadable at `/messages/{id}/raw`.
    pub(crate) blob_id: String,
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct MessageQuery {
    /// Folder (mailbox) id; all folders when absent.
    pub(crate) folder: Option<String>,
    /// Text search over subject, addresses and body.
    pub(crate) q: Option<String>,
    #[serde(default)]
    pub(crate) page: u32,
    #[serde(default = "default_per_page")]
    pub(crate) per_page: u32,
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct AttachmentQuery {
    /// File name to offer on download; the blob id when absent.
    pub(crate) name: Option<String>,
    /// MIME type; `application/octet-stream` when absent or malformed.
    #[serde(rename = "type")]
    pub(crate) mime: Option<String>,
}

/// Resolve the mailbox address of an account and open its JMAP session.
async fn session_for(state: &AdminState, id: &str) -> AppResult<(String, UserSession)> {
    let account = accounts::fetch(state, id).await?;
    let email = account["emailAddress"]
        .as_str()
        .filter(|e| !e.is_empty())
        .ok_or(AppError::NotFound("mailbox"))?
        .to_owned();
    let session = state.stalwart.user_session(&email).await?;
    Ok((email, session))
}

fn mailboxes_calls(account: &str) -> Vec<Value> {
    vec![json!([
        "Mailbox/get",
        {
            "accountId": account,
            "ids": Value::Null,
            "properties": ["id", "name", "parentId", "role", "totalEmails", "unreadEmails"],
        },
        "m"
    ])]
}

/// JMAP `Email/query` filter: an `inMailbox` and/or a `text` condition.
pub(crate) fn query_filter(folder: Option<&str>, text: Option<&str>) -> Value {
    let mut conditions = Vec::new();
    if let Some(folder) = folder {
        conditions.push(json!({ "inMailbox": folder }));
    }
    if let Some(text) = text {
        conditions.push(json!({ "text": text }));
    }
    match conditions.len() {
        0 => json!({}),
        1 => conditions.remove(0),
        _ => json!({ "operator": "AND", "conditions": conditions }),
    }
}

fn messages_calls(account: &str, filter: &Value, position: u32, limit: u32) -> Vec<Value> {
    vec![
        json!([
            "Email/query",
            {
                "accountId": account,
                "filter": filter,
                "sort": [{ "property": "receivedAt", "isAscending": false }],
                "position": position,
                "limit": limit,
                "calculateTotal": true,
            },
            "q"
        ]),
        json!([
            "Email/get",
            {
                "accountId": account,
                "#ids": { "resultOf": "q", "name": "Email/query", "path": "/ids" },
                "properties": SUMMARY_PROPERTIES,
            },
            "g"
        ]),
    ]
}

fn message_calls(account: &str, id: &str) -> Vec<Value> {
    vec![json!([
        "Email/get",
        {
            "accountId": account,
            "ids": [id],
            "properties": MESSAGE_PROPERTIES,
            "fetchTextBodyValues": true,
            "fetchHTMLBodyValues": true,
        },
        "g"
    ])]
}

fn raw_calls(account: &str, id: &str) -> Vec<Value> {
    vec![json!([
        "Email/get",
        { "accountId": account, "ids": [id], "properties": ["blobId", "subject"] },
        "g"
    ])]
}

fn str_of(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}

fn timestamp(v: &Value) -> DateTime<Utc> {
    optional_timestamp(v).unwrap_or_else(|| {
        DateTime::from_timestamp(0, 0).expect("the Unix epoch is a valid timestamp")
    })
}

fn optional_timestamp(v: &Value) -> Option<DateTime<Utc>> {
    v.as_str().and_then(|s| s.parse().ok())
}

fn addr(v: &Value) -> Option<Addr> {
    let email = v["email"].as_str().filter(|e| !e.is_empty())?;
    Some(Addr {
        name: v["name"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned),
        email: email.to_owned(),
    })
}

fn addrs(v: &Value) -> Vec<Addr> {
    v.as_array()
        .map(|list| list.iter().filter_map(addr).collect())
        .unwrap_or_default()
}

pub(crate) fn folder(v: &Value) -> Folder {
    Folder {
        id: str_of(v, "id"),
        name: str_of(v, "name"),
        parent_id: v["parentId"].as_str().map(str::to_owned),
        role: v["role"].as_str().map(str::to_owned),
        total: saturate(v["totalEmails"].as_u64().unwrap_or(0)),
        unread: saturate(v["unreadEmails"].as_u64().unwrap_or(0)),
    }
}

pub(crate) fn summary(v: &Value) -> MessageSummary {
    MessageSummary {
        id: str_of(v, "id"),
        subject: v["subject"].as_str().map(str::to_owned),
        from: addrs(&v["from"]),
        to: addrs(&v["to"]),
        received_at: timestamp(&v["receivedAt"]),
        size: v["size"].as_u64().unwrap_or(0),
        seen: v["keywords"]["$seen"].as_bool().unwrap_or(false),
        has_attachment: v["hasAttachment"].as_bool().unwrap_or(false),
        preview: v["preview"]
            .as_str()
            .filter(|p| !p.is_empty())
            .map(str::to_owned),
    }
}

/// The text of the first body part of the given media type, from `bodyValues`.
fn body(v: &Value, property: &str, mime: &str) -> Option<String> {
    let part = v[property]
        .as_array()?
        .iter()
        .find(|p| p["type"].as_str() == Some(mime))?;
    let part_id = part["partId"].as_str()?;
    let text = v["bodyValues"][part_id]["value"].as_str()?;
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

fn push_attachment(
    out: &mut Vec<Attachment>,
    seen: &mut BTreeSet<String>,
    part: &Value,
) -> Option<()> {
    let blob_id = part["blobId"].as_str().filter(|b| !b.is_empty())?;
    if !seen.insert(blob_id.to_owned()) {
        return None;
    }
    let inline = part["cid"].is_string() || part["disposition"].as_str() == Some("inline");
    out.push(Attachment {
        blob_id: blob_id.to_owned(),
        name: part["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .map(str::to_owned),
        mime: part["type"]
            .as_str()
            .filter(|t| !t.is_empty())
            .unwrap_or("application/octet-stream")
            .to_owned(),
        size: part["size"].as_u64().unwrap_or(0),
        inline,
    });
    Some(())
}

/// Attachments of a message: the `attachments` array plus inline (`cid:`) body parts.
fn attachments(v: &Value) -> Vec<Attachment> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for part in v["attachments"].as_array().into_iter().flatten() {
        push_attachment(&mut out, &mut seen, part);
    }
    for property in ["htmlBody", "textBody"] {
        for part in v[property].as_array().into_iter().flatten() {
            if part["cid"].is_string() || part["disposition"].as_str() == Some("inline") {
                push_attachment(&mut out, &mut seen, part);
            }
        }
    }
    out
}

pub(crate) fn message_detail(v: &Value) -> Message {
    Message {
        summary: summary(v),
        cc: addrs(&v["cc"]),
        reply_to: addrs(&v["replyTo"]),
        sent_at: optional_timestamp(&v["sentAt"]),
        text_body: body(v, "textBody", "text/plain"),
        html_body: body(v, "htmlBody", "text/html").map(|html| sanitize_html(&html)),
        attachments: attachments(v),
        blob_id: str_of(v, "blobId"),
    }
}

/// File name for a download: ASCII, no path separators or header-breaking characters.
pub(crate) fn safe_filename(name: Option<&str>, fallback: &str) -> String {
    let cleaned: String = name
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii() && !c.is_ascii_control() && !matches!(c, '"' | '\\' | '/'))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn safe_mime(mime: Option<&str>) -> String {
    let value = mime.unwrap_or("application/octet-stream").trim();
    let usable = !value.is_empty()
        && value
            .bytes()
            .all(|b| (b.is_ascii_graphic() || b == b' ') && b != b'"' && b != b'\\');
    if usable {
        value.to_owned()
    } else {
        "application/octet-stream".to_owned()
    }
}

fn raw_filename(subject: Option<&str>) -> String {
    match subject.map(str::trim).filter(|s| !s.is_empty()) {
        Some(subject) => format!("{}.eml", safe_filename(Some(subject), "message")),
        None => "message.eml".to_owned(),
    }
}

/// Wrap an upstream blob response as a streamed download; the body is never buffered whole.
fn stream(upstream: reqwest::Response, mime: &str, filename: &str) -> AppResult<Response> {
    let content_type = HeaderValue::from_str(mime)
        .map_err(|_| AppError::invalid("validation.content_type", "invalid MIME type"))?;
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
        .map_err(|_| AppError::invalid("validation.filename", "invalid file name"))?;
    let content_length = upstream.headers().get(CONTENT_LENGTH).cloned();
    let mut response = Response::new(Body::from_stream(upstream.bytes_stream()));
    response.headers_mut().insert(CONTENT_TYPE, content_type);
    response
        .headers_mut()
        .insert(CONTENT_DISPOSITION, disposition);
    if let Some(length) = content_length {
        response.headers_mut().insert(CONTENT_LENGTH, length);
    }
    Ok(response)
}

#[utoipa::path(get, path = "/api/v1/accounts/{id}/mailboxes", tag = "mail",
    params(("id" = String, Path)), responses((status = 200, body = [Folder])))]
pub(crate) async fn mailboxes(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<Vec<Folder>>> {
    if !op.can(Capability::ManageMail) {
        op.require(Capability::ReadMail)?;
    }
    let (email, session) = session_for(&state, &id).await?;
    audit::run(&state.db, &op, "mail.folders", &email, json!({}), async {
        let out = state
            .stalwart
            .call(
                As::Mailbox(&email),
                &[MAIL],
                mailboxes_calls(&session.mail_account),
            )
            .await?;
        let mut folders: Vec<Folder> = out
            .first()
            .and_then(|r| r["list"].as_array())
            .map(|list| list.iter().map(folder).collect())
            .unwrap_or_default();
        folders.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Json(folders))
    })
    .await
}

#[utoipa::path(get, path = "/api/v1/accounts/{id}/messages", tag = "mail",
    params(("id" = String, Path), MessageQuery),
    responses((status = 200, body = Page<MessageSummary>)))]
pub(crate) async fn messages(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Query(q): Query<MessageQuery>,
) -> AppResult<Json<Page<MessageSummary>>> {
    op.require(Capability::ReadMail)?;
    let (email, session) = session_for(&state, &id).await?;
    let per_page = q.per_page.clamp(1, 200);
    let folder = q.folder.as_deref().map(str::trim).filter(|f| !f.is_empty());
    let text = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let details = json!({ "folder": folder, "q": text, "page": q.page, "per_page": per_page });
    audit::run(&state.db, &op, "mail.list", &email, details, async {
        let filter = query_filter(folder, text);
        let calls = messages_calls(
            &session.mail_account,
            &filter,
            q.page.saturating_mul(per_page),
            per_page,
        );
        let out = state
            .stalwart
            .call(As::Mailbox(&email), &[MAIL], calls)
            .await?;
        let ids = out
            .first()
            .and_then(|r| r["ids"].as_array())
            .map_or(0, Vec::len);
        let total = out
            .first()
            .and_then(|r| r["total"].as_u64())
            .unwrap_or(ids as u64);
        let items = out
            .get(1)
            .and_then(|r| r["list"].as_array())
            .map(|list| list.iter().map(summary).collect())
            .unwrap_or_default();
        Ok(Json(Page { total, items }))
    })
    .await
}

#[utoipa::path(get, path = "/api/v1/accounts/{id}/messages/{message_id}", tag = "mail",
    params(("id" = String, Path), ("message_id" = String, Path)),
    responses((status = 200, body = Message), (status = 404)))]
pub(crate) async fn message(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path((id, message_id)): Path<(String, String)>,
) -> AppResult<Json<Message>> {
    op.require(Capability::ReadMail)?;
    let (email, session) = session_for(&state, &id).await?;
    let read = read_message(&state, &session, &message_id).await;
    let details = json!({
        "message_id": message_id,
        "subject": read.as_ref().ok().and_then(|m| m.summary.subject.clone()),
    });
    audit::run(&state.db, &op, "mail.read", &email, details, async { read })
        .await
        .map(Json)
}

async fn read_message(
    state: &AdminState,
    session: &UserSession,
    message_id: &str,
) -> AppResult<Message> {
    let out = state
        .stalwart
        .call(
            As::Mailbox(&session.email),
            &[MAIL],
            message_calls(&session.mail_account, message_id),
        )
        .await?;
    let object = out
        .first()
        .and_then(|r| r["list"].as_array())
        .and_then(|list| list.first())
        .cloned()
        .ok_or(AppError::NotFound("message"))?;
    Ok(message_detail(&object))
}

#[utoipa::path(get, path = "/api/v1/accounts/{id}/messages/{message_id}/raw", tag = "mail",
    params(("id" = String, Path), ("message_id" = String, Path)),
    responses((status = 200, description = "Raw RFC 5322 message", content_type = "message/rfc822")))]
pub(crate) async fn raw(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path((id, message_id)): Path<(String, String)>,
) -> AppResult<Response> {
    op.require(Capability::ReadMail)?;
    let (email, session) = session_for(&state, &id).await?;
    let details = json!({ "message_id": &message_id });
    audit::run(&state.db, &op, "mail.download", &email, details, async {
        let fetched = state
            .stalwart
            .call(
                As::Mailbox(&email),
                &[MAIL],
                raw_calls(&session.mail_account, &message_id),
            )
            .await?;
        let object = fetched
            .first()
            .and_then(|r| r["list"].as_array())
            .and_then(|list| list.first())
            .ok_or(AppError::NotFound("message"))?;
        let blob_id = object["blobId"]
            .as_str()
            .filter(|b| !b.is_empty())
            .ok_or_else(|| AppError::upstream("message has no blobId"))?;
        let name = raw_filename(object["subject"].as_str());
        let upstream = state
            .stalwart
            .download(
                &session,
                &session.mail_account,
                blob_id,
                &name,
                "message/rfc822",
            )
            .await?;
        stream(upstream, "message/rfc822", &name)
    })
    .await
}

#[utoipa::path(get, path = "/api/v1/accounts/{id}/attachments/{blob_id}", tag = "mail",
    params(("id" = String, Path), ("blob_id" = String, Path), AttachmentQuery),
    responses((status = 200, description = "Attachment", content_type = "application/octet-stream")))]
pub(crate) async fn attachment(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path((id, blob_id)): Path<(String, String)>,
    Query(q): Query<AttachmentQuery>,
) -> AppResult<Response> {
    op.require(Capability::ReadMail)?;
    let (email, session) = session_for(&state, &id).await?;
    let name = safe_filename(q.name.as_deref(), &blob_id);
    let mime = safe_mime(q.mime.as_deref());
    let details = json!({ "blob_id": &blob_id, "name": &name });
    audit::run(&state.db, &op, "mail.download", &email, details, async {
        let upstream = state
            .stalwart
            .download(&session, &session.mail_account, &blob_id, &name, &mime)
            .await?;
        stream(upstream, &mime, &name)
    })
    .await
}

/// Counts from Stalwart as `u32`, saturating instead of truncating.
fn saturate(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json_request(calls: &[Value]) -> String {
        serde_json::to_string(&json!({ "using": [MAIL], "methodCalls": calls })).unwrap()
    }

    #[test]
    fn folder_maps_jmap_shape() {
        let raw = json!({
            "id": "f1",
            "name": "Inbox",
            "parentId": null,
            "role": "inbox",
            "totalEmails": 12,
            "unreadEmails": 3,
        });
        let mapped = folder(&raw);
        assert_eq!(mapped.id, "f1");
        assert_eq!(mapped.name, "Inbox");
        assert_eq!(mapped.parent_id, None);
        assert_eq!(mapped.role.as_deref(), Some("inbox"));
        assert_eq!(mapped.total, 12);
        assert_eq!(mapped.unread, 3);

        let nested = folder(&json!({ "id": "f2", "name": "Archive", "parentId": "f1" }));
        assert_eq!(nested.parent_id.as_deref(), Some("f1"));
        assert_eq!(nested.role, None);
        assert_eq!(nested.total, 0);
    }

    #[test]
    fn summary_maps_jmap_shape() {
        let raw = json!({
            "id": "e1",
            "subject": "Invoice",
            "from": [{ "name": "Alice", "email": "alice@example.com" }],
            "to": [{ "email": "bob@example.org" }],
            "receivedAt": "2026-01-02T03:04:05Z",
            "size": 2048,
            "keywords": { "$seen": true },
            "hasAttachment": true,
            "preview": "Please find attached",
        });
        let mapped = summary(&raw);
        assert_eq!(mapped.id, "e1");
        assert_eq!(mapped.subject.as_deref(), Some("Invoice"));
        assert_eq!(mapped.from[0].name.as_deref(), Some("Alice"));
        assert_eq!(mapped.from[0].email, "alice@example.com");
        assert_eq!(mapped.to[0].name, None);
        assert_eq!(mapped.to[0].email, "bob@example.org");
        assert_eq!(
            mapped.received_at,
            "2026-01-02T03:04:05Z".parse::<DateTime<Utc>>().unwrap()
        );
        assert_eq!(mapped.size, 2048);
        assert!(mapped.seen);
        assert!(mapped.has_attachment);
        assert_eq!(mapped.preview.as_deref(), Some("Please find attached"));

        let unseen = summary(&json!({ "id": "e2", "keywords": {} }));
        assert!(!unseen.seen);
        assert!(!unseen.has_attachment);
        assert_eq!(unseen.subject, None);
        assert_eq!(unseen.received_at, DateTime::from_timestamp(0, 0).unwrap());
    }

    #[test]
    fn message_maps_bodies_and_attachments() {
        let raw = json!({
            "id": "e1",
            "blobId": "blob-message",
            "subject": "Hi",
            "from": [{ "email": "alice@example.com" }],
            "to": [{ "email": "bob@example.org" }],
            "cc": [{ "email": "carol@example.org" }],
            "replyTo": [{ "email": "reply@example.org" }],
            "receivedAt": "2026-01-02T03:04:05Z",
            "sentAt": "2026-01-02T03:00:00Z",
            "size": 100,
            "keywords": {},
            "hasAttachment": true,
            "preview": "hi",
            "textBody": [
                { "partId": "1", "blobId": "blob-text", "type": "text/plain", "size": 2 }
            ],
            "htmlBody": [
                { "partId": "2", "blobId": "blob-html", "type": "text/html", "size": 40 },
                { "partId": "3", "blobId": "blob-inline", "type": "image/png", "size": 50,
                  "cid": "inline@example.org", "disposition": "inline" }
            ],
            "bodyValues": {
                "1": { "value": "hi" },
                "2": { "value": "<p>hi <a href=\"https://example.org\">x</a><script>bad()</script></p>" }
            },
            "attachments": [
                { "blobId": "blob-file", "name": "report.pdf", "type": "application/pdf",
                  "size": 500, "disposition": "attachment" }
            ]
        });
        let mapped = message_detail(&raw);
        assert_eq!(mapped.summary.id, "e1");
        assert_eq!(mapped.blob_id, "blob-message");
        assert_eq!(mapped.cc[0].email, "carol@example.org");
        assert_eq!(mapped.reply_to[0].email, "reply@example.org");
        assert_eq!(
            mapped.sent_at,
            Some("2026-01-02T03:00:00Z".parse::<DateTime<Utc>>().unwrap())
        );
        assert_eq!(mapped.text_body.as_deref(), Some("hi"));

        let html = mapped.html_body.unwrap();
        assert!(html.contains("<a href=\"https://example.org\""), "{html}");
        assert!(html.contains("rel=\"noopener noreferrer\""), "{html}");
        assert!(html.contains("target=\"_blank\""), "{html}");
        assert!(!html.contains("script"), "{html}");

        assert_eq!(mapped.attachments.len(), 2);
        let file = mapped
            .attachments
            .iter()
            .find(|a| a.blob_id == "blob-file")
            .unwrap();
        assert_eq!(file.name.as_deref(), Some("report.pdf"));
        assert_eq!(file.mime, "application/pdf");
        assert_eq!(file.size, 500);
        assert!(!file.inline);
        let inline = mapped
            .attachments
            .iter()
            .find(|a| a.blob_id == "blob-inline")
            .unwrap();
        assert!(inline.inline);
        assert_eq!(inline.mime, "image/png");
    }

    #[test]
    fn query_filter_combines_folder_and_text() {
        assert_eq!(query_filter(None, None), json!({}));
        assert_eq!(query_filter(Some("f1"), None), json!({ "inMailbox": "f1" }));
        assert_eq!(query_filter(None, Some("hi")), json!({ "text": "hi" }));
        assert_eq!(
            query_filter(Some("f1"), Some("hi")),
            json!({ "operator": "AND", "conditions": [{ "inMailbox": "f1" }, { "text": "hi" }] })
        );
    }

    #[test]
    fn requests_never_change_flags() {
        let account = "acc";
        let calls: Vec<Value> = [
            mailboxes_calls(account),
            messages_calls(account, &query_filter(Some("f1"), Some("hi")), 0, 50),
            message_calls(account, "e1"),
            raw_calls(account, "e1"),
        ]
        .concat();
        let request = json_request(&calls);
        for forbidden in ["$seen", "Email/set", "Mailbox/set", "Email/import"] {
            assert!(
                !request.contains(forbidden),
                "request must not contain {forbidden}: {request}"
            );
        }
        assert!(request.contains("Email/query"), "{request}");
        assert!(request.contains("Email/get"), "{request}");
        assert!(request.contains("inMailbox"), "{request}");
    }

    #[test]
    fn download_names_are_safe() {
        assert_eq!(safe_filename(Some("report.pdf"), "b1"), "report.pdf");
        assert_eq!(safe_filename(Some("a/b\"c\\d"), "b1"), "abcd");
        assert_eq!(safe_filename(Some("   "), "b1"), "b1");
        assert_eq!(safe_filename(None, "b1"), "b1");
        assert_eq!(safe_mime(Some("image/png")), "image/png");
        assert_eq!(
            safe_mime(Some("text/plain; charset=utf-8")),
            "text/plain; charset=utf-8"
        );
        assert_eq!(safe_mime(Some("bad\"\r\n")), "application/octet-stream");
        assert_eq!(safe_mime(None), "application/octet-stream");
        assert_eq!(
            raw_filename(Some("Quarterly report")),
            "Quarterly report.eml"
        );
        assert_eq!(raw_filename(None), "message.eml");
    }
}
