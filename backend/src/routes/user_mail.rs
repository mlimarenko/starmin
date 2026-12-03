//! Typed personal-mail API; no browser-supplied account or generic JMAP method.

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Row, Transaction};
use std::sync::Arc;
use utoipa::{IntoParams, OpenApi, ToSchema};

use crate::app::UserState;
use crate::audit;
use crate::auth::user::User;
use crate::error::{AppError, AppResult};
use crate::jmap::{MAIL, SUBMISSION, UserJmap};
use crate::mail::mime::{Compose, ComposeAddress, ComposeAttachment};
use crate::mail::{self, MailIdentity, PersonalMessage, PersonalSummary};
use crate::page::{Page, default_per_page};
use crate::routes::mail::{Folder, SUMMARY_PROPERTIES, query_filter, safe_filename};

const RESERVE_SEND: &str = "INSERT INTO mail_operations (issuer, subject, account_id, operation_id, request_hash, source_draft_id, status) VALUES ($1,$2,$3,$4,$5,$6,'pending') ON CONFLICT DO NOTHING";

pub(crate) fn router() -> Router<Arc<UserState>> {
    Router::new()
        .route("/mail/folders", get(folders).post(create_folder))
        .route(
            "/mail/folders/{id}",
            axum::routing::patch(rename_folder).delete(delete_folder),
        )
        .route("/mail/messages", get(messages))
        .route("/mail/messages/{id}", get(message).patch(change_message))
        .route("/mail/messages/{id}/raw", get(raw))
        .route("/mail/messages/{id}/parts/{blob}", get(part))
        .route("/mail/messages/{id}/reply", get(reply))
        .route("/mail/messages/{id}/forward", get(forward))
        .route("/mail/threads/{id}", get(thread))
        .route("/mail/identities", get(identities))
        .route("/mail/drafts", post(save_draft))
        .route("/mail/drafts/{id}", get(draft))
        .route("/mail/uploads", post(upload))
        .route("/mail/send", post(send))
        .route("/mail/operations/{id}", get(operation))
        .layer(DefaultBodyLimit::max(36 * 1024 * 1024))
}

#[derive(OpenApi)]
#[openapi(paths(folders, create_folder, rename_folder, delete_folder, messages, message,
    change_message, raw, part, reply, forward, thread, identities, save_draft, draft, upload, send, operation),
    components(schemas(Folder, PersonalMessage, PersonalSummary, MailIdentity, Compose,
    ComposeAddress, ComposeAttachment, FolderWrite, MessageAction, MessageChange,
    MutationResult, DraftWrite, DraftResult, UploadRequest, UploadResult, SendRequest,
    SendResult, Page<PersonalSummary>)))]
pub(crate) struct Api;

#[derive(Deserialize, IntoParams)]
pub(crate) struct MailQuery {
    pub(crate) folder: Option<String>,
    pub(crate) q: Option<String>,
    #[serde(default)]
    pub(crate) page: u32,
    #[serde(default = "default_per_page")]
    pub(crate) per_page: u32,
}

#[derive(Deserialize, IntoParams)]
pub(crate) struct ReadQuery {
    /// HTTPS images are stripped until the owner opts in for this read.
    #[serde(default)]
    pub(crate) remote: bool,
    #[serde(default)]
    pub(crate) all: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FolderWrite {
    pub(crate) name: String,
    pub(crate) parent_id: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MessageAction {
    Seen,
    Unseen,
    Star,
    Unstar,
    Move,
    Copy,
    Archive,
    Junk,
    Trash,
    Delete,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MessageChange {
    pub(crate) action: MessageAction,
    pub(crate) folder_id: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct MutationResult {
    pub(crate) id: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DraftWrite {
    pub(crate) compose: Compose,
    pub(crate) previous_id: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct DraftResult {
    pub(crate) id: String,
    /// The saved draft's own part identities. A client that composed from a forward
    /// source must replace its stale source blob ids with these before the next save.
    pub(crate) attachments: Vec<ComposeAttachment>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UploadRequest {
    pub(crate) name: String,
    pub(crate) mime: String,
    /// Base64 of at most 25 MiB; upload response is confined to the owner's account.
    pub(crate) data: String,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct UploadResult {
    pub(crate) blob_id: String,
    pub(crate) name: String,
    pub(crate) mime: String,
    pub(crate) size: u64,
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SendRequest {
    /// A stable browser-generated key. Reusing it never dispatches submission again.
    pub(crate) operation_id: String,
    /// A native draft can be dispatched only once, even with a different operation key.
    pub(crate) draft_id: String,
    pub(crate) compose: Compose,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SendResult {
    pub(crate) operation_id: String,
    /// `pending`: reserved/uncertain, never retry. `sent`: submitted. `rejected`:
    /// proven not queued, including a conclusive native prequeue rejection after
    /// method invocation. The draft is released, but this key remains terminal.
    pub(crate) status: String,
    pub(crate) email_id: Option<String>,
    pub(crate) submission_id: Option<String>,
    pub(crate) filed: bool,
}

async fn native_folders(user: &User) -> AppResult<Value> {
    user.jmap
        .call(
            MAIL,
            "Mailbox/get",
            json!({"ids": null,
        "properties": ["id", "name", "parentId", "role", "totalEmails", "unreadEmails"]}),
        )
        .await
}

async fn owned_folder(user: &User, id: &str) -> AppResult<Value> {
    mail::object_id(id)?;
    let out = user
        .jmap
        .call(MAIL, "Mailbox/get", json!({"ids": [id]}))
        .await?;
    mail::list(&out)?
        .iter()
        .find(|folder| folder["id"] == id)
        .cloned()
        .ok_or(AppError::NotFound("folder"))
}

async fn role_folder(user: &User, role: &str) -> AppResult<String> {
    mail::list(&native_folders(user).await?)?
        .iter()
        .find(|folder| folder["role"] == role)
        .and_then(|folder| folder["id"].as_str())
        .map(str::to_owned)
        .ok_or(AppError::NotFound("role folder"))
}

#[utoipa::path(get, path = "/api/v1/mail/folders", operation_id = "user_mail_folders", tag = "personal mail",
    responses((status = 200, body = [Folder])))]
async fn folders(user: User) -> AppResult<Json<Vec<Folder>>> {
    let mut folders: Vec<_> = mail::list(&native_folders(&user).await?)?
        .iter()
        .map(crate::routes::mail::folder)
        .collect();
    folders.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(folders))
}

async fn folder_fields(user: &User, input: &FolderWrite) -> AppResult<Value> {
    if input.name.trim().is_empty()
        || input.name.len() > 256
        || input.name.chars().any(char::is_control)
    {
        return Err(AppError::invalid(
            "mail.invalid_folder",
            "Invalid folder name",
        ));
    }
    if let Some(parent) = &input.parent_id {
        owned_folder(user, parent).await?;
    }
    Ok(json!({"name": input.name.trim(), "parentId": input.parent_id}))
}

#[utoipa::path(post, path = "/api/v1/mail/folders", operation_id = "user_mail_create_folder", tag = "personal mail",
    request_body = FolderWrite, responses((status = 200, body = MutationResult)))]
async fn create_folder(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<FolderWrite>,
) -> AppResult<Json<MutationResult>> {
    let fields = folder_fields(&user, &input).await?;
    audit::run(
        &state.db,
        &user,
        "mail.folder.create",
        user.jmap.account(MAIL)?,
        json!({}),
        async {
            let out = user
                .jmap
                .call(MAIL, "Mailbox/set", json!({"create": {"message": fields}}))
                .await?;
            Ok(Json(MutationResult {
                id: mail::created_id(&out)?,
            }))
        },
    )
    .await
}

#[utoipa::path(patch, path = "/api/v1/mail/folders/{id}", operation_id = "user_mail_rename_folder", tag = "personal mail",
    params(("id" = String, Path)), request_body = FolderWrite, responses((status = 200, body = MutationResult)))]
async fn rename_folder(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
    Json(input): Json<FolderWrite>,
) -> AppResult<Json<MutationResult>> {
    owned_folder(&user, &id).await?;
    let fields = folder_fields(&user, &input).await?;
    if input.parent_id.as_deref() == Some(&id) {
        return Err(AppError::invalid(
            "mail.invalid_folder",
            "Folder cannot contain itself",
        ));
    }
    audit::run(
        &state.db,
        &user,
        "mail.folder.update",
        user.jmap.account(MAIL)?,
        json!({}),
        async {
            let out = user
                .jmap
                .call(MAIL, "Mailbox/set", json!({"update": {&id: fields}}))
                .await?;
            mail::set_confirmed(&out, "updated", &id)?;
            Ok(Json(MutationResult { id }))
        },
    )
    .await
}

#[utoipa::path(delete, path = "/api/v1/mail/folders/{id}", operation_id = "user_mail_delete_folder", tag = "personal mail",
    params(("id" = String, Path)), responses((status = 200, body = MutationResult)))]
async fn delete_folder(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
) -> AppResult<Json<MutationResult>> {
    let folder = owned_folder(&user, &id).await?;
    if folder["role"].is_string() {
        return Err(AppError::Forbidden);
    }
    audit::run(
        &state.db,
        &user,
        "mail.folder.delete",
        user.jmap.account(MAIL)?,
        json!({}),
        async {
            // Native refusal for a nonempty folder is intentional; never destroy contained mail.
            let out = user
                .jmap
                .call(
                    MAIL,
                    "Mailbox/set",
                    json!({"destroy": [&id], "onDestroyRemoveEmails": false}),
                )
                .await?;
            mail::set_confirmed(&out, "destroyed", &id)?;
            Ok(Json(MutationResult { id }))
        },
    )
    .await
}

#[utoipa::path(get, path = "/api/v1/mail/messages", operation_id = "user_mail_messages", tag = "personal mail",
    params(MailQuery), responses((status = 200, body = Page<PersonalSummary>)))]
async fn messages(
    user: User,
    Query(input): Query<MailQuery>,
) -> AppResult<Json<Page<PersonalSummary>>> {
    if let Some(folder) = &input.folder {
        owned_folder(&user, folder).await?;
    }
    if input.q.as_ref().is_some_and(|q| q.len() > 1024) {
        return Err(AppError::invalid(
            "mail.invalid_search",
            "Search is too long",
        ));
    }
    let limit = input.per_page.clamp(1, 100);
    let out = user.jmap.call(MAIL, "Email/query", json!({
        "filter": query_filter(input.folder.as_deref(), input.q.as_deref().filter(|q| !q.trim().is_empty())),
        "sort": [{"property": "receivedAt", "isAscending": false}], "calculateTotal": true,
        "position": input.page.saturating_mul(limit), "limit": limit})).await?;
    let ids = out["ids"]
        .as_array()
        .ok_or_else(|| AppError::upstream("Native message ids missing"))?;
    let mut properties = SUMMARY_PROPERTIES.to_vec();
    properties.extend(["threadId", "mailboxIds"]);
    let fetched = user
        .jmap
        .call(
            MAIL,
            "Email/get",
            json!({"ids": ids, "properties": properties}),
        )
        .await?;
    Ok(Json(Page {
        total: out["total"].as_u64().unwrap_or(ids.len() as u64),
        items: mail::list(&fetched)?.iter().map(mail::summary).collect(),
    }))
}

#[utoipa::path(get, path = "/api/v1/mail/messages/{id}", operation_id = "user_mail_message", tag = "personal mail",
    params(("id" = String, Path), ReadQuery), responses((status = 200, body = PersonalMessage)))]
async fn message(
    user: User,
    Path(id): Path<String>,
    Query(input): Query<ReadQuery>,
) -> AppResult<Json<PersonalMessage>> {
    // Reading does not implicitly mutate flags. Seen/unseen are explicit audited controls.
    Ok(Json(mail::detail(
        &mail::native_message(&user.jmap, &id).await?,
        input.remote,
    )))
}

#[utoipa::path(get, path = "/api/v1/mail/threads/{id}", operation_id = "user_mail_thread", tag = "personal mail",
    params(("id" = String, Path)), responses((status = 200, body = [PersonalMessage])))]
async fn thread(user: User, Path(id): Path<String>) -> AppResult<Json<Vec<PersonalMessage>>> {
    mail::object_id(&id)?;
    let out = user
        .jmap
        .call(MAIL, "Thread/get", json!({"ids": [&id]}))
        .await?;
    let object = mail::list(&out)?
        .iter()
        .find(|item| item["id"] == id)
        .ok_or(AppError::NotFound("thread"))?;
    let ids = object["emailIds"]
        .as_array()
        .filter(|ids| ids.len() <= 100)
        .ok_or_else(|| AppError::invalid("mail.thread_too_large", "Thread exceeds 100 messages"))?;
    let fetched = user
        .jmap
        .call(
            MAIL,
            "Email/get",
            json!({"ids": ids, "properties": mail::message_properties(),
        "fetchTextBodyValues": true, "fetchHTMLBodyValues": true}),
        )
        .await?;
    let mut messages: Vec<_> = mail::list(&fetched)?
        .iter()
        .map(|value| mail::detail(value, false))
        .collect();
    messages.sort_by_key(|message| message.message.summary.received_at);
    Ok(Json(messages))
}

fn change_patch(change: &MessageChange, destination: Option<&str>) -> Value {
    match change.action {
        MessageAction::Seen => json!({"keywords/$seen": true}),
        MessageAction::Unseen => json!({"keywords/$seen": null}),
        MessageAction::Star => json!({"keywords/$flagged": true}),
        MessageAction::Unstar => json!({"keywords/$flagged": null}),
        MessageAction::Copy => {
            json!({format!("mailboxIds/{}", escaped_mailbox_id(destination.unwrap_or_default())): true})
        }
        _ => json!({"mailboxIds": {destination.unwrap_or_default(): true}}),
    }
}

#[utoipa::path(patch, path = "/api/v1/mail/messages/{id}", operation_id = "user_mail_change_message", tag = "personal mail",
    params(("id" = String, Path)), request_body = MessageChange, responses((status = 200, body = MutationResult)))]
async fn change_message(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
    Json(input): Json<MessageChange>,
) -> AppResult<Json<MutationResult>> {
    mail::native_message(&user.jmap, &id).await?;
    let destination = match input.action {
        MessageAction::Archive => Some(role_folder(&user, "archive").await?),
        MessageAction::Junk => Some(role_folder(&user, "junk").await?),
        MessageAction::Trash => Some(role_folder(&user, "trash").await?),
        MessageAction::Move | MessageAction::Copy => {
            let folder = input.folder_id.as_deref().ok_or_else(|| {
                AppError::invalid("mail.folder_required", "A destination folder is required")
            })?;
            owned_folder(&user, folder).await?;
            Some(folder.into())
        }
        _ => None,
    };
    audit::run(
        &state.db,
        &user,
        "mail.message.change",
        user.jmap.account(MAIL)?,
        json!({}),
        async {
            let (args, key) = if matches!(input.action, MessageAction::Delete) {
                (json!({"destroy": [&id]}), "destroyed")
            } else {
                (
                    json!({"update": {&id: change_patch(&input, destination.as_deref())}}),
                    "updated",
                )
            };
            let out = user.jmap.call(MAIL, "Email/set", args).await?;
            mail::set_confirmed(&out, key, &id)?;
            Ok(Json(MutationResult { id }))
        },
    )
    .await
}

fn download(bytes: Vec<u8>, mime: &str, name: &str, inline: bool) -> AppResult<Response> {
    let mut response = Response::new(Body::from(bytes));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(mime).map_err(|_| AppError::upstream("Invalid native part type"))?,
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!(
            "{}; filename=\"{}\"",
            if inline { "inline" } else { "attachment" },
            safe_filename(Some(name), "attachment")
        ))
        .map_err(|_| AppError::upstream("Invalid native part filename"))?,
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    Ok(response)
}

#[utoipa::path(get, path = "/api/v1/mail/messages/{id}/raw", operation_id = "user_mail_raw", tag = "personal mail",
    params(("id" = String, Path)), responses((status = 200, content_type = "message/rfc822", body = String)))]
async fn raw(user: User, Path(id): Path<String>) -> AppResult<Response> {
    let message = mail::native_message(&user.jmap, &id).await?;
    let blob = message["blobId"]
        .as_str()
        .ok_or(AppError::NotFound("message blob"))?;
    download(
        user.jmap
            .download(
                MAIL,
                blob,
                "message.eml",
                "message/rfc822",
                crate::jmap::MAX_BLOB,
            )
            .await?,
        "message/rfc822",
        "message.eml",
        false,
    )
}

#[utoipa::path(get, path = "/api/v1/mail/messages/{id}/parts/{blob}", operation_id = "user_mail_part", tag = "personal mail",
    params(("id" = String, Path), ("blob" = String, Path)), responses((status = 200, content_type = "application/octet-stream", body = String)))]
async fn part(user: User, Path((id, blob)): Path<(String, String)>) -> AppResult<Response> {
    let part = mail::owned_part(&user.jmap, &id, &blob).await?;
    let name = part.name.as_deref().unwrap_or("attachment");
    download(
        user.jmap
            .download(MAIL, &blob, name, &part.mime, crate::jmap::MAX_BLOB)
            .await?,
        &part.mime,
        name,
        mail::raster(&part.mime),
    )
}

#[utoipa::path(get, path = "/api/v1/mail/identities", operation_id = "user_mail_identities", tag = "personal mail",
    responses((status = 200, body = [MailIdentity])))]
async fn identities(user: User) -> AppResult<Json<Vec<MailIdentity>>> {
    Ok(Json(mail::identities(&user.jmap).await?))
}

#[utoipa::path(get, path = "/api/v1/mail/messages/{id}/reply", operation_id = "user_mail_reply", tag = "personal mail",
    params(("id" = String, Path), ReadQuery), responses((status = 200, body = Compose)))]
async fn reply(
    user: User,
    Path(id): Path<String>,
    Query(input): Query<ReadQuery>,
) -> AppResult<Json<Compose>> {
    let source = mail::native_message(&user.jmap, &id).await?;
    let identities = mail::identities(&user.jmap).await?;
    let first = identities.first().ok_or(AppError::NotFound("identity"))?;
    let own = identities
        .iter()
        .map(|identity| identity.email.clone())
        .collect::<Vec<_>>();
    let (to, cc) = mail::mime::reply_recipients(&source, &own, input.all);
    let detail = crate::routes::mail::message_detail(&source);
    let subject = detail.summary.subject.unwrap_or_default();
    let subject = if subject.to_ascii_lowercase().starts_with("re:") {
        subject
    } else {
        format!("Re: {subject}")
    };
    let quote = detail
        .text_body
        .unwrap_or_default()
        .lines()
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(Json(Compose {
        identity_id: first.id.clone(),
        to,
        cc,
        bcc: Vec::new(),
        subject,
        text: format!("\n\n{quote}"),
        html: None,
        attachments: Vec::new(),
        reply_to_message: Some(id),
        forward_of_message: None,
    }))
}

/// Forward: a fresh message that owns the source's parts. Recipients start blank and the
/// source Bcc is never consulted. The raw plain and rich bodies are copied verbatim and
/// every representable part is carried over with its exact name, MIME type, cid and
/// inline disposition; an unrepresentable shape is refused, never flattened.
#[utoipa::path(get, path = "/api/v1/mail/messages/{id}/forward", operation_id = "user_mail_forward", tag = "personal mail",
    params(("id" = String, Path)), responses((status = 200, body = Compose)))]
async fn forward(user: User, Path(id): Path<String>) -> AppResult<Json<Compose>> {
    let source = mail::bounded_message(&user.jmap, &id, mail::body::MAX_BODY_VALUE_BYTES).await?;
    let bodies = mail::body::restore(&source)?;
    let identities = mail::identities(&user.jmap).await?;
    let first = identities.first().ok_or(AppError::NotFound("identity"))?;
    let subject = crate::routes::mail::message_detail(&source)
        .summary
        .subject
        .unwrap_or_default();
    let subject = if subject.to_ascii_lowercase().starts_with("fwd:") {
        subject
    } else {
        format!("Fwd: {subject}")
    };
    Ok(Json(Compose {
        identity_id: first.id.clone(),
        to: Vec::new(),
        cc: Vec::new(),
        bcc: Vec::new(),
        subject,
        text: bodies.text,
        html: bodies.html,
        attachments: bodies.attachments,
        reply_to_message: None,
        forward_of_message: Some(id),
    }))
}

/// Prove every attachment belongs to the owner. Candidates are checked in order: the
/// previous native draft, then the forward source message, each by exact blob, name,
/// MIME type, cid and inline disposition; only then this owner's own recent upload.
/// A bare blob id is never trusted.
async fn check_attachments(
    state: &UserState,
    user: &User,
    compose: &Compose,
    previous: Option<&Value>,
    origin: Option<&Value>,
) -> AppResult<()> {
    let mut total = 0_u64;
    for file in &compose.attachments {
        let owned = [previous, origin]
            .into_iter()
            .flatten()
            .find_map(|source| mail::matching_part(source, file, compose.html.is_none()));
        let size = if let Some(part) = owned {
            part["size"].as_u64().unwrap_or(0)
        } else {
            let size: Option<i64> = sqlx::query_scalar("SELECT size FROM mail_uploads WHERE issuer=$1 AND subject=$2 AND account_id=$3 AND blob_id=$4 AND mime=$5 AND created_at > now() - interval '7 days'")
                .bind(&user.issuer).bind(&user.subject).bind(user.jmap.account(MAIL)?).bind(&file.blob_id).bind(&file.mime)
                .fetch_optional(&state.db).await?;
            u64::try_from(size.ok_or(AppError::NotFound("owned upload"))?)
                .map_err(AppError::internal)?
        };
        total = total.saturating_add(size);
        if total > 25 * 1024 * 1024 {
            return Err(AppError::invalid(
                "mail.attachment_too_large",
                "Attachments exceed 25 MiB in total",
            ));
        }
    }
    Ok(())
}

async fn native_draft(user: &User, id: &str) -> AppResult<Value> {
    let source = mail::native_message(&user.jmap, id).await?;
    if source["keywords"]["$draft"] != true {
        return Err(AppError::NotFound("draft"));
    }
    Ok(source)
}

/// Restoration read: bodies are bounded and their completeness is checked by the
/// restoration gate, so a huge draft cannot be silently shortened and overwritten.
async fn bounded_draft(user: &User, id: &str) -> AppResult<Value> {
    let source = mail::bounded_message(&user.jmap, id, mail::body::MAX_BODY_VALUE_BYTES).await?;
    if source["keywords"]["$draft"] != true {
        return Err(AppError::NotFound("draft"));
    }
    Ok(source)
}

/// Compare a source snapshot with its current native form, ignoring only the collection
/// `_native_state` token, which the server advances for unrelated concurrent writes.
/// Every server-owned field of the original draft is retained, so an edited or replaced
/// source is never mistaken for the submitted one.
fn source_unchanged(snapshot: &Value, current: &Value) -> bool {
    fn without_state(mut value: Value) -> Value {
        if let Some(object) = value.as_object_mut() {
            object.remove("_native_state");
        }
        value
    }
    without_state(snapshot.clone()) == without_state(current.clone())
}

/// JMAP mailbox-id escaping: `~` first, then `/`.
fn escaped_mailbox_id(id: &str) -> String {
    id.replace('~', "~0").replace('/', "~1")
}

/// After `status='sent'` is recorded, filing and source removal must never turn a
/// confirmed submission into an ambiguous failure. A native failure here is logged and
/// reported as `filed: false`; this function cannot fail the confirmed send.
async fn confirm_filed(
    jmap: &UserJmap,
    email_id: &str,
    sent: &str,
    drafts: &str,
    draft_id: &str,
    snapshot: &Value,
) -> bool {
    if file_submitted(jmap, email_id, sent, drafts).await.is_err() {
        tracing::warn!(phase = "filing", "confirmed send filing was not confirmed");
        return false;
    }
    if destroy_source(jmap, draft_id, snapshot).await.is_ok() {
        true
    } else {
        tracing::warn!(
            phase = "cleanup",
            "confirmed send source cleanup was not confirmed"
        );
        false
    }
}

/// File the operation's own freshly created message by moving it out of Drafts and into
/// Sent with one property patch. Deliberately no `ifInState`: the patch is confined to
/// the instance this operation created, so an unrelated global collection change — for
/// example a self-delivery — can never block filing, and every other membership is kept.
async fn file_submitted(
    jmap: &UserJmap,
    email_id: &str,
    sent: &str,
    drafts: &str,
) -> AppResult<()> {
    let patch = json!({
        "keywords/$draft": null,
        format!("mailboxIds/{}", escaped_mailbox_id(sent)): true,
        format!("mailboxIds/{}", escaped_mailbox_id(drafts)): null,
    });
    let out = jmap
        .call(MAIL, "Email/set", json!({"update": {email_id: patch}}))
        .await?;
    mail::set_confirmed(&out, "updated", email_id)
}

/// Remove the original draft only after proving its current native form still equals the
/// preflight snapshot apart from the collection state token, then destroy it under one
/// current-state condition. `NotFound` means the original no longer exists; a
/// changed object, another read error or a rejected conditional destroy all keep the
/// operation honestly `filed: false` without a retry.
async fn destroy_source(jmap: &UserJmap, draft_id: &str, snapshot: &Value) -> AppResult<()> {
    let current = match mail::native_message(jmap, draft_id).await {
        Ok(current) => current,
        Err(AppError::NotFound(_)) => return Ok(()),
        Err(error) => return Err(error),
    };
    if !source_unchanged(snapshot, &current) {
        return Err(AppError::conflict(
            "stalwart.source_changed",
            "Original draft changed after submission; it was not removed",
        ));
    }
    let out = jmap
        .call(
            MAIL,
            "Email/set",
            json!({"ifInState": current["_native_state"], "destroy": [draft_id]}),
        )
        .await?;
    mail::set_confirmed(&out, "destroyed", draft_id)
}

/// Serialize replacement and reservation for this native draft across tabs and processes.
/// The lock is held until native replacement finishes, or a reservation is committed.
async fn lock_draft<'a>(
    state: &'a UserState,
    user: &User,
    id: &str,
) -> AppResult<Transaction<'a, Postgres>> {
    let key = serde_json::to_string(&(&user.issuer, &user.subject, user.jmap.account(MAIL)?, id))
        .map_err(AppError::internal)?;
    let mut transaction = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(key)
        .execute(&mut *transaction)
        .await?;
    Ok(transaction)
}

#[utoipa::path(post, path = "/api/v1/mail/drafts", operation_id = "user_mail_save_draft", tag = "personal mail",
    request_body = DraftWrite, responses((status = 200, body = DraftResult)))]
async fn save_draft(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<DraftWrite>,
) -> AppResult<Json<DraftResult>> {
    input.compose.validate(false)?;
    let mut lock = if let Some(id) = &input.previous_id {
        Some(lock_draft(&state, &user, id).await?)
    } else {
        None
    };
    if let Some(id) = &input.previous_id {
        let reserved: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mail_operations WHERE issuer=$1 AND subject=$2 AND account_id=$3 AND source_draft_id=$4)")
            .bind(&user.issuer).bind(&user.subject).bind(user.jmap.account(MAIL)?).bind(id).fetch_one(&mut **lock.as_mut().expect("existing draft has its transaction lock")).await?;
        if reserved {
            return Err(AppError::conflict(
                "mail.draft_locked",
                "Draft has a send operation; inspect its outcome before composing a different message",
            ));
        }
    }
    let previous = if let Some(id) = &input.previous_id {
        Some(native_draft(&user, id).await?)
    } else {
        None
    };
    // The forward source is consulted only for the first save: afterwards the draft
    // owns its own parts and the previous draft is the authority.
    let origin = match (previous.is_none(), &input.compose.forward_of_message) {
        (true, Some(id)) => {
            Some(mail::bounded_message(&user.jmap, id, mail::body::MAX_BODY_VALUE_BYTES).await?)
        }
        _ => None,
    };
    check_attachments(
        &state,
        &user,
        &input.compose,
        previous.as_ref(),
        origin.as_ref(),
    )
    .await?;
    let folder = role_folder(&user, "drafts").await?;
    let (mut email, _) = mail::compose_email(&user.jmap, &input.compose, &folder, true).await?;
    if input.compose.reply_to_message.is_none()
        && input.compose.forward_of_message.is_none()
        && let Some(previous) = &previous
    {
        for field in ["inReplyTo", "references"] {
            if previous[field].is_array() {
                email[field] = previous[field].clone();
            }
        }
    }
    let result = audit::run(
        &state.db,
        &user,
        "mail.draft.save",
        user.jmap.account(MAIL)?,
        json!({}),
        async {
            // Bodies are immutable in Email/update. Confirm replacement before removing the old draft.
            let out = user
                .jmap
                .call(MAIL, "Email/set", json!({"ifInState": previous.as_ref().map(|value| &value["_native_state"]), "create": {"message": email}}))
                .await?;
            let id = mail::created_id(&out)?;
            let new_state = out["newState"].as_str().ok_or_else(|| AppError::upstream("Native mail create state is missing"))?;
            // The new message owns its parts: report their canonical identities so a
            // client that composed from a forward source stops citing the old ones.
            let attachments = confirm_replacement(async {
                let created = mail::get(&user.jmap, "Email/get", &id, &["id", "attachments", "textBody", "htmlBody"]).await?;
                let attachments = saved_attachments(&created, input.compose.attachments.len())?;
                if let Some(previous) = &input.previous_id {
                    let out = user
                        .jmap
                        .call(MAIL, "Email/set", json!({"ifInState": new_state, "destroy": [previous]}))
                        .await?;
                    mail::set_confirmed(&out, "destroyed", previous)?;
                }
                Ok(attachments)
            }.await)?;
            Ok(Json(DraftResult { id, attachments }))
        },
    )
    .await;
    if let Some(lock) = lock {
        lock.commit().await?;
    }
    result
}

/// Once create succeeds, a failed readback or delete cannot be a safe 4xx rejection.
/// The editor must stop autosave and inspect the native drafts, not create another copy.
fn confirm_replacement<T>(outcome: AppResult<T>) -> AppResult<T> {
    outcome.map_err(|_| {
        AppError::upstream("Draft replacement outcome is unknown; inspect drafts before retrying")
    })
}

fn saved_attachments(value: &Value, expected: usize) -> AppResult<Vec<ComposeAttachment>> {
    let attachments = mail::body::restore_attachments(value)?;
    if attachments.len() != expected {
        return Err(AppError::upstream(
            "Created draft attachment readback is incomplete",
        ));
    }
    Ok(attachments)
}

#[utoipa::path(get, path = "/api/v1/mail/drafts/{id}", operation_id = "user_mail_draft", tag = "personal mail",
    params(("id" = String, Path)), responses((status = 200, body = Compose)))]
async fn draft(user: User, Path(id): Path<String>) -> AppResult<Json<Compose>> {
    // A bounded read plus the restoration gate keep the raw rich HTML exact. The gate
    // refuses any shape this composer cannot write back before the draft is shown.
    let source = bounded_draft(&user, &id).await?;
    let bodies = mail::body::restore(&source)?;
    let detail = mail::detail(&source, false);
    let identities = mail::identities(&user.jmap).await?;
    let from = detail
        .message
        .summary
        .from
        .first()
        .ok_or(AppError::NotFound("draft identity"))?;
    let identity = identities
        .iter()
        .find(|identity| identity.email.eq_ignore_ascii_case(&from.email))
        .ok_or(AppError::NotFound("draft identity"))?;
    Ok(Json(Compose {
        identity_id: identity.id.clone(),
        to: detail
            .message
            .summary
            .to
            .iter()
            .map(mail::address)
            .collect(),
        cc: detail.message.cc.iter().map(mail::address).collect(),
        bcc: detail.bcc,
        subject: detail.message.summary.subject.unwrap_or_default(),
        text: bodies.text,
        html: bodies.html,
        attachments: bodies.attachments,
        reply_to_message: None,
        forward_of_message: None,
    }))
}

#[utoipa::path(post, path = "/api/v1/mail/uploads", operation_id = "user_mail_upload", tag = "personal mail",
    request_body = UploadRequest, responses((status = 200, body = UploadResult)))]
async fn upload(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<UploadRequest>,
) -> AppResult<Json<UploadResult>> {
    let check = Compose {
        identity_id: "upload".into(),
        to: Vec::new(),
        cc: Vec::new(),
        bcc: Vec::new(),
        subject: String::new(),
        text: String::new(),
        html: None,
        attachments: vec![ComposeAttachment {
            blob_id: "upload".into(),
            name: Some(input.name.clone()),
            mime: input.mime.clone(),
            cid: None,
            inline: false,
        }],
        reply_to_message: None,
        forward_of_message: None,
    };
    check.validate(false)?;
    if input.data.len() > 35 * 1024 * 1024 {
        return Err(AppError::invalid(
            "mail.attachment_too_large",
            "Upload exceeds 25 MiB",
        ));
    }
    let bytes = STANDARD
        .decode(&input.data)
        .map_err(|_| AppError::invalid("mail.invalid_attachment", "Invalid base64 attachment"))?;
    let size = bytes.len() as u64;
    audit::run(&state.db, &user, "mail.upload", user.jmap.account(MAIL)?, json!({}), async {
        let out = user.jmap.upload(MAIL, bytes, &input.mime).await?;
        let blob = out["blobId"].as_str().ok_or_else(|| AppError::upstream("Upload blob missing"))?;
        sqlx::query("INSERT INTO mail_uploads (issuer, subject, account_id, blob_id, mime, size) VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (issuer, subject, account_id, blob_id) DO UPDATE SET created_at=now(), mime=excluded.mime, size=excluded.size")
            .bind(&user.issuer).bind(&user.subject).bind(user.jmap.account(MAIL)?).bind(blob).bind(&input.mime)
            .bind(i64::try_from(size).map_err(AppError::internal)?).execute(&state.db).await?;
        Ok(Json(UploadResult { blob_id: blob.into(), name: input.name, mime: input.mime, size }))
    }).await
}

fn valid_operation(id: &str) -> bool {
    (16..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

async fn read_operation(
    state: &UserState,
    user: &User,
    id: &str,
    draft_id: Option<&str>,
) -> AppResult<(String, SendResult)> {
    if !valid_operation(id) {
        return Err(AppError::invalid(
            "mail.invalid_operation",
            "Invalid operation key",
        ));
    }
    let row = sqlx::query("SELECT operation_id,request_hash,status,email_id,submission_id,filed FROM mail_operations WHERE issuer=$1 AND subject=$2 AND account_id=$3 AND (operation_id=$4 OR source_draft_id=$5) ORDER BY (operation_id=$4) DESC LIMIT 1")
        .bind(&user.issuer).bind(&user.subject).bind(user.jmap.account(MAIL)?).bind(id).bind(draft_id).fetch_optional(&state.db).await?
        .ok_or(AppError::NotFound("send operation"))?;
    Ok((
        row.try_get("request_hash")?,
        SendResult {
            operation_id: row.try_get("operation_id")?,
            status: row.try_get("status")?,
            email_id: row.try_get("email_id")?,
            submission_id: row.try_get("submission_id")?,
            filed: row.try_get("filed")?,
        },
    ))
}

#[utoipa::path(get, path = "/api/v1/mail/operations/{id}", operation_id = "user_mail_operation", tag = "personal mail",
    params(("id" = String, Path)), responses((status = 200, body = SendResult)))]
async fn operation(
    State(state): State<Arc<UserState>>,
    user: User,
    Path(id): Path<String>,
) -> AppResult<Json<SendResult>> {
    Ok(Json(read_operation(&state, &user, &id, None).await?.1))
}

#[utoipa::path(post, path = "/api/v1/mail/send", operation_id = "user_mail_send", tag = "personal mail",
    request_body = SendRequest, responses((status = 200, body = SendResult)))]
async fn send(
    State(state): State<Arc<UserState>>,
    user: User,
    Json(input): Json<SendRequest>,
) -> AppResult<Json<SendResult>> {
    input.compose.validate(true)?;
    if !valid_operation(&input.operation_id) {
        return Err(AppError::invalid(
            "mail.invalid_operation",
            "Invalid operation key",
        ));
    }
    mail::object_id(&input.draft_id)?;
    let hash = hex::encode(Sha256::digest(
        serde_json::to_vec(&(&input.draft_id, &input.compose)).map_err(AppError::internal)?,
    ));
    // Persist before dispatch, and use the unique key as the cross-process/cross-tab send lock.
    let mut reservation = lock_draft(&state, &user, &input.draft_id).await?;
    let existing: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mail_operations WHERE issuer=$1 AND subject=$2 AND account_id=$3 AND (operation_id=$4 OR source_draft_id=$5))")
        .bind(&user.issuer).bind(&user.subject).bind(user.jmap.account(MAIL)?)
        .bind(&input.operation_id).bind(&input.draft_id).fetch_one(&mut *reservation).await?;
    if existing {
        reservation.commit().await?;
        return existing_send(&state, &user, &input, &hash).await;
    }
    let key = SendReservation {
        issuer: &user.issuer,
        subject: &user.subject,
        account: user.jmap.account(MAIL)?,
        operation: &input.operation_id,
        hash: &hash,
        draft: &input.draft_id,
    };
    let (inserted, prepared) = reserve_validated(
        &mut reservation,
        &key,
        send_preflight(&state, &user, &input),
    )
    .await?;
    reservation.commit().await?;
    if !inserted {
        return existing_send(&state, &user, &input, &hash).await;
    }
    let PreparedSend {
        email,
        from,
        sent,
        drafts,
        source,
    } = prepared;
    audit::run(&state.db, &user, "mail.send", user.jmap.account(MAIL)?, json!({}), async {
        let create = async {
            let out = user.jmap.call(MAIL, "Email/set", json!({"ifInState": source["_native_state"], "create": {"message": email}})).await?;
            let id = mail::created_id(&out)?;
            let recorded = sqlx::query("UPDATE mail_operations SET email_id=$5 WHERE issuer=$1 AND subject=$2 AND account_id=$3 AND operation_id=$4")
                .bind(&user.issuer).bind(&user.subject).bind(user.jmap.account(MAIL)?).bind(&input.operation_id).bind(&id).execute(&state.db).await?;
            if recorded.rows_affected() != 1 { return Err(AppError::internal("Send reservation disappeared")); }
            Ok(id)
        }.await;
        let email_id = match create {
            Ok(id) => id,
            Err(error) => {
                // Even an unknown Email/create outcome cannot have submitted mail: that
                // method is invoked only below. Retain this terminal key and release
                // the source draft. An orphan unsent native message may need inspection.
                sqlx::query(REJECT_SEND).bind(&user.issuer).bind(&user.subject).bind(user.jmap.account(MAIL)?)
                    .bind(&input.operation_id).execute(&state.db).await?;
                return Err(error);
            }
        };
        // One dispatch. Record confirmation before any fallible filing or cleanup step.
        let envelope = input.compose.envelope(&from);
        let out = user.jmap.call(SUBMISSION, "EmailSubmission/set", json!({
            "create": {"message": {"emailId": email_id, "identityId": input.compose.identity_id, "envelope": envelope}}
        })).await?;
        let submission_id = {
            let mut connection = state.db.acquire().await?;
            settle_submission(&mut connection, &key, &email_id, &envelope, &out, |id| submission_readback(&user.jmap, id)).await?
        };
        let filed = confirm_filed(&user.jmap, &email_id, &sent, &drafts, &input.draft_id, &source).await;
        // Persisting the filing flag is best effort: the submission is already confirmed,
        // so a failed write is logged distinctly and must never become an ambiguous 502.
        let recorded = sqlx::query("UPDATE mail_operations SET filed=$5 WHERE issuer=$1 AND subject=$2 AND account_id=$3 AND operation_id=$4")
            .bind(&user.issuer).bind(&user.subject).bind(user.jmap.account(MAIL)?).bind(&input.operation_id).bind(filed).execute(&state.db).await
            .is_ok_and(|result| result.rows_affected() == 1);
        if !recorded { tracing::warn!(phase = "recording", "confirmed send filing flag was not confirmed"); }
        let filed = filed && recorded;
        Ok(Json(SendResult { operation_id: input.operation_id.clone(), status: "sent".into(), email_id: Some(email_id), submission_id: Some(submission_id), filed }))
    }).await
}

const REJECT_SEND: &str = "UPDATE mail_operations SET status='rejected', source_draft_id=NULL WHERE issuer=$1 AND subject=$2 AND account_id=$3 AND operation_id=$4 AND status='pending' AND submission_id IS NULL";

async fn submission_readback(jmap: &UserJmap, id: String) -> AppResult<Value> {
    jmap.call(
        SUBMISSION,
        "EmailSubmission/get",
        json!({
            "ids": [id], "properties": ["id", "emailId", "undoStatus", "deliveryStatus"]
        }),
    )
    .await
}

/// Only a source-proven native prequeue rejection can release a dispatched call.
/// Transport failures never reach this function; contradictory responses stay pending.
async fn settle_submission<F: std::future::Future<Output = AppResult<Value>>>(
    db: &mut sqlx::PgConnection,
    key: &SendReservation<'_>,
    email: &str,
    envelope: &Value,
    out: &Value,
    readback: impl FnOnce(String) -> F,
) -> AppResult<String> {
    let outcome = mail::submission_outcome(out, key.account, email);
    let initially_final = matches!(&outcome, mail::SubmissionOutcome::InitialFinal(_));
    let (id, queued) = match outcome {
        mail::SubmissionOutcome::Queued(id) => (id, true),
        mail::SubmissionOutcome::InitialFinal(id) | mail::SubmissionOutcome::Unconfirmed(id) => {
            (id, false)
        }
        mail::SubmissionOutcome::RejectedBeforeQueue => {
            // Both fragments are constants; all external values remain bound parameters.
            let query = format!("{REJECT_SEND} AND email_id=$5 AND source_draft_id=$6");
            let changed = sqlx::query(sqlx::AssertSqlSafe(query))
                .bind(key.issuer)
                .bind(key.subject)
                .bind(key.account)
                .bind(key.operation)
                .bind(email)
                .bind(key.draft)
                .execute(&mut *db)
                .await?
                .rows_affected();
            if changed != 1 {
                return Err(AppError::internal(
                    "Native rejection did not match the reserved message",
                ));
            }
            return Err(AppError::conflict(
                "stalwart.rejected",
                "Submission was rejected before queueing",
            ));
        }
        mail::SubmissionOutcome::Ambiguous => {
            return Err(AppError::upstream("Native submission outcome is unknown"));
        }
    };
    // Commit the native identity before any fallible readback. Unknown outcomes keep
    // both this identity and the source-draft lock; operation GET never redispatches.
    let changed = sqlx::query("UPDATE mail_operations SET submission_id=$7 WHERE issuer=$1 AND subject=$2 AND account_id=$3 AND operation_id=$4 AND status='pending' AND email_id=$5 AND source_draft_id=$6 AND submission_id IS NULL")
        .bind(key.issuer).bind(key.subject).bind(key.account).bind(key.operation).bind(email).bind(key.draft).bind(&id)
        .execute(&mut *db).await?.rows_affected();
    if changed != 1 {
        return Err(AppError::internal(
            "Native submission did not match its reservation",
        ));
    }
    if !queued {
        if initially_final {
            let result = readback(id.clone()).await?;
            if mail::final_submission_rejected(&result, key.account, &id, email, envelope) {
                let changed = sqlx::query("UPDATE mail_operations SET status='rejected', source_draft_id=NULL WHERE issuer=$1 AND subject=$2 AND account_id=$3 AND operation_id=$4 AND status='pending' AND email_id=$5 AND source_draft_id=$6 AND submission_id=$7")
                    .bind(key.issuer).bind(key.subject).bind(key.account).bind(key.operation).bind(email).bind(key.draft).bind(&id)
                    .execute(&mut *db).await?.rows_affected();
                if changed != 1 {
                    return Err(AppError::internal(
                        "Native rejection did not match its reservation",
                    ));
                }
                return Err(AppError::conflict(
                    "stalwart.rejected",
                    "Submission was rejected before queueing",
                ));
            }
        }
        return Err(AppError::upstream("Native submission outcome is unknown"));
    }
    let changed = sqlx::query("UPDATE mail_operations SET status='sent' WHERE issuer=$1 AND subject=$2 AND account_id=$3 AND operation_id=$4 AND status='pending' AND email_id=$5 AND source_draft_id=$6 AND submission_id=$7")
        .bind(key.issuer).bind(key.subject).bind(key.account).bind(key.operation).bind(email).bind(key.draft).bind(&id)
        .execute(&mut *db).await?.rows_affected();
    if changed != 1 {
        return Err(AppError::internal(
            "Confirmed submission did not match its reservation",
        ));
    }
    Ok(id)
}

#[derive(Clone, Copy)]
struct SendReservation<'a> {
    issuer: &'a str,
    subject: &'a str,
    account: &'a str,
    operation: &'a str,
    hash: &'a str,
    draft: &'a str,
}

/// Validation cannot leave a row behind; this ordering is shared with the DB regression.
async fn reserve_validated<T>(
    transaction: &mut Transaction<'_, Postgres>,
    key: &SendReservation<'_>,
    preflight: impl std::future::Future<Output = AppResult<T>>,
) -> AppResult<(bool, T)> {
    let prepared = preflight.await?;
    let inserted = sqlx::query(RESERVE_SEND)
        .bind(key.issuer)
        .bind(key.subject)
        .bind(key.account)
        .bind(key.operation)
        .bind(key.hash)
        .bind(key.draft)
        .execute(&mut **transaction)
        .await?
        .rows_affected()
        == 1;
    Ok((inserted, prepared))
}

struct PreparedSend {
    email: Value,
    from: String,
    sent: String,
    drafts: String,
    /// Exact pre-submission snapshot of the source draft. Retention is what makes the
    /// later conditional removal safe: a changed or replaced object is never destroyed.
    source: Value,
}

async fn send_preflight(
    state: &UserState,
    user: &User,
    input: &SendRequest,
) -> AppResult<PreparedSend> {
    // Reads only, while the caller holds the draft serialization lock.
    user.jmap.account(SUBMISSION)?;
    let source = native_draft(user, &input.draft_id).await?;
    check_attachments(state, user, &input.compose, Some(&source), None).await?;
    let drafts = role_folder(user, "drafts").await?;
    let sent = role_folder(user, "sent").await?;
    let (mut email, from) = mail::compose_email(&user.jmap, &input.compose, &drafts, false).await?;
    if input.compose.reply_to_message.is_none() && input.compose.forward_of_message.is_none() {
        for field in ["inReplyTo", "references"] {
            if source[field].is_array() {
                email[field] = source[field].clone();
            }
        }
    }
    Ok(PreparedSend {
        email,
        from,
        sent,
        drafts,
        source,
    })
}

async fn existing_send(
    state: &UserState,
    user: &User,
    input: &SendRequest,
    hash: &str,
) -> AppResult<Json<SendResult>> {
    let (existing_hash, result) =
        read_operation(state, user, &input.operation_id, Some(&input.draft_id)).await?;
    if existing_hash != hash {
        return Err(AppError::conflict(
            "mail.operation_conflict",
            "Operation key already belongs to a different message",
        ));
    }
    Ok(Json(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jmap::{CORE, JmapTransport};
    use axum::http::HeaderMap;
    use std::sync::Arc;
    use std::sync::Mutex;
    #[test]
    fn saved_attachment_readback_cannot_silently_drop_expected_parts() {
        assert!(saved_attachments(&json!({"id": "created"}), 1).is_err());
        assert!(saved_attachments(&json!({"attachments": []}), 1).is_err());
        assert!(
            saved_attachments(&json!({"attachments": []}), 0)
                .unwrap()
                .is_empty()
        );
        let image = json!({"partId":"image", "blobId":"created-image", "type":"image/png",
            "cid":"pic@example.org", "disposition":"inline"});
        let native = json!({"attachments":[], "textBody":[image.clone()], "htmlBody":[image]});
        let parts = saved_attachments(&native, 1).unwrap();
        assert_eq!(parts[0].blob_id, "created-image");
        assert!(parts[0].inline);
        assert!(saved_attachments(&native, 0).is_err());
        let mut located = native;
        located["textBody"][0]["location"] = json!("logo.png");
        located["htmlBody"][0]["location"] = json!("logo.png");
        assert!(saved_attachments(&located, 1).is_err());
    }
    #[test]
    fn post_create_confirmation_failures_never_look_like_safe_preflight_rejections() {
        for error in [
            AppError::NotFound("created draft"),
            AppError::invalid("mail.unsupported_draft", "Invalid native part"),
            AppError::conflict("stalwart.state_mismatch", "State changed"),
            AppError::Unauthorized,
        ] {
            assert!(matches!(
                confirm_replacement::<()>(Err(error)),
                Err(AppError::Upstream(_))
            ));
        }
        assert_eq!(
            confirm_replacement(Ok("owned-draft")).unwrap(),
            "owned-draft"
        );
    }
    async fn database() -> Option<sqlx::PgPool> {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("STARMIN_TEST_REQUIRE_DB").is_err(),
                "DATABASE_URL is required"
            );
            return None;
        };
        let pool = sqlx::PgPool::connect(&url).await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        Some(pool)
    }
    #[tokio::test]
    async fn native_submission_rejection_settles_only_proven_prequeue_outcomes() {
        let Some(pool) = database().await else {
            return;
        };
        let mut transaction = pool.begin().await.unwrap();
        let subject = format!("mail-native-{:016x}", rand::random::<u64>());
        let responses = [
            (
                json!({"accountId": "own", "notCreated": {"message": {"type": "forbiddenMailFrom"}}}),
                true,
            ),
            (
                json!({"accountId": "own", "notCreated": {"message": {"type": "serverFail"}}}),
                false,
            ),
            (
                json!({"accountId": "own", "created": {"message": {"id": "submission"}}, "notCreated": {"message": {"type": "forbiddenMailFrom"}}}),
                false,
            ),
            (
                json!({"accountId": "own", "created": "malformed", "notCreated": {"message": {"type": "forbiddenMailFrom"}}}),
                false,
            ),
            (
                json!({"accountId": "foreign", "notCreated": {"message": {"type": "forbiddenMailFrom"}}}),
                false,
            ),
        ];
        for (index, (response, released)) in responses.into_iter().enumerate() {
            let operation = format!("operation-{index:016}");
            let draft = format!("draft-{index}");
            let retry_operation = format!("retry-{index:016}");
            let key = SendReservation {
                issuer: "https://example.org",
                subject: &subject,
                account: "own",
                operation: &operation,
                hash: "hash",
                draft: &draft,
            };
            assert!(
                reserve_validated(&mut transaction, &key, async { Ok(()) })
                    .await
                    .unwrap()
                    .0
            );
            sqlx::query("UPDATE mail_operations SET email_id='owned-email' WHERE subject=$1 AND operation_id=$2")
                .bind(&subject).bind(&operation).execute(&mut *transaction).await.unwrap();
            // Exercise exactly the production settlement path after a bound native call.
            assert!(
                settle_submission(
                    &mut transaction,
                    &key,
                    "owned-email",
                    &json!({}),
                    &response,
                    |_| async { panic!("unexpected readback") }
                )
                .await
                .is_err()
            );
            let (status, source): (String, Option<String>) = sqlx::query_as("SELECT status,source_draft_id FROM mail_operations WHERE subject=$1 AND operation_id=$2")
                .bind(&subject).bind(&operation).fetch_one(&mut *transaction).await.unwrap();
            assert_eq!(status, if released { "rejected" } else { "pending" });
            assert_eq!(source.is_none(), released);
            assert!(
                !reserve_validated(&mut transaction, &key, async { Ok(()) })
                    .await
                    .unwrap()
                    .0
            );
            let retry = SendReservation {
                operation: &retry_operation,
                ..key
            };
            assert_eq!(
                reserve_validated(&mut transaction, &retry, async { Ok(()) })
                    .await
                    .unwrap()
                    .0,
                released
            );
        }
        transaction.rollback().await.unwrap();
    }

    fn final_readback_fixture(kind: &str) -> AppResult<Value> {
        if kind == "timeout" {
            return Err(AppError::upstream("readback timeout"));
        }
        let mut result = json!({"accountId": "own", "state": "s1", "notFound": [], "list": [{
            "id": "submission", "emailId": "email", "undoStatus": "final", "deliveryStatus": {
                "TO@example.org": {"delivered": "no", "smtpReply": "550 5.1.1 Unknown recipient", "displayed": "unknown"},
                "blind@example.org": {"delivered": "no", "smtpReply": "450 4.1.1 Try later", "displayed": "unknown"}
            }
        }]});
        match kind {
            "partial" => {
                result["list"][0]["deliveryStatus"]["blind@example.org"]["delivered"] =
                    json!("unknown");
            }
            "missing-bcc" => {
                result["list"][0]["deliveryStatus"]
                    .as_object_mut()
                    .unwrap()
                    .remove("blind@example.org");
            }
            "foreign" => result["list"][0]["id"] = json!("other-submission"),
            "canceled" => result["list"][0]["undoStatus"] = json!("canceled"),
            "boolean-displayed" => {
                result["list"][0]["deliveryStatus"]["blind@example.org"]["displayed"] =
                    json!(false);
            }
            _ => (),
        }
        Ok(result)
    }

    fn created_submission_fixture(state: &str) -> Value {
        let mut native = json!({"accountId": "own", "created": {"message": {"id": "submission", "undoStatus": state}}});
        if state == "missing" {
            native["created"]["message"]
                .as_object_mut()
                .unwrap()
                .remove("undoStatus");
        }
        native
    }

    #[tokio::test]
    async fn initial_submission_state_controls_readback_lock_and_idempotent_replay() {
        let Some(pool) = database().await else {
            return;
        };
        let mut transaction = pool.begin().await.unwrap();
        let subject = format!("submission-{:016x}", rand::random::<u64>());
        let envelope =
            json!({"rcptTo": [{"email": "to@example.org"}, {"email": "blind@example.org"}]});
        for (index, (initial, readback_kind, expected)) in [
            ("pending", "must-not-read", "sent"),
            ("final", "rejected", "rejected"),
            ("final", "partial", "pending"),
            ("final", "missing-bcc", "pending"),
            ("final", "timeout", "pending"),
            ("final", "foreign", "pending"),
            ("final", "canceled", "pending"),
            ("final", "boolean-displayed", "pending"),
            ("canceled", "must-not-read", "pending"),
            ("missing", "must-not-read", "pending"),
        ]
        .into_iter()
        .enumerate()
        {
            let operation = format!("operation-{index:016}");
            let draft = format!("draft-{index}");
            let key = SendReservation {
                issuer: "https://example.org",
                subject: &subject,
                account: "own",
                operation: &operation,
                draft: &draft,
                hash: "hash",
            };
            assert!(
                reserve_validated(&mut transaction, &key, async { Ok(()) })
                    .await
                    .unwrap()
                    .0
            );
            sqlx::query(
                "UPDATE mail_operations SET email_id='email' WHERE subject=$1 AND operation_id=$2",
            )
            .bind(&subject)
            .bind(&operation)
            .execute(&mut *transaction)
            .await
            .unwrap();
            let native = created_submission_fixture(initial);
            let calls = std::sync::atomic::AtomicUsize::new(0);
            let outcome = settle_submission(
                &mut transaction,
                &key,
                "email",
                &envelope,
                &native,
                |_| async {
                    calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    assert_ne!(readback_kind, "must-not-read");
                    final_readback_fixture(readback_kind)
                },
            )
            .await;
            assert_eq!(
                calls.load(std::sync::atomic::Ordering::SeqCst),
                usize::from(initial == "final")
            );
            if expected == "sent" {
                assert_eq!(outcome.unwrap(), "submission");
            } else if expected == "rejected" {
                assert_eq!(outcome.unwrap_err().code(), "stalwart.rejected");
            } else {
                assert!(outcome.is_err());
            }
            let (status, source, submission, filed): (String, Option<String>, Option<String>, bool) = sqlx::query_as("SELECT status,source_draft_id,submission_id,filed FROM mail_operations WHERE subject=$1 AND operation_id=$2")
                .bind(&subject).bind(&operation).fetch_one(&mut *transaction).await.unwrap();
            assert_eq!(status, expected);
            assert_eq!(submission.as_deref(), Some("submission"));
            assert!(!filed);
            assert_eq!(source.is_none(), expected == "rejected");
            // Neither an identical replay nor a fresh key may reuse a locked draft;
            // only a terminal prequeue rejection permits an explicit new operation.
            assert!(
                !reserve_validated(&mut transaction, &key, async { Ok(()) })
                    .await
                    .unwrap()
                    .0
            );
            let retry_operation = format!("retry-{index:016}");
            let retry = SendReservation {
                operation: &retry_operation,
                ..key
            };
            assert_eq!(
                reserve_validated(&mut transaction, &retry, async { Ok(()) })
                    .await
                    .unwrap()
                    .0,
                expected == "rejected"
            );
        }
        transaction.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn native_rejection_cannot_release_a_different_reserved_email() {
        let Some(pool) = database().await else {
            return;
        };
        let mut transaction = pool.begin().await.unwrap();
        let subject = format!("mail-bound-{:016x}", rand::random::<u64>());
        let key = SendReservation {
            issuer: "https://example.org",
            subject: &subject,
            account: "own",
            operation: "operation-00000001",
            hash: "hash",
            draft: "draft",
        };
        assert!(
            reserve_validated(&mut transaction, &key, async { Ok(()) })
                .await
                .unwrap()
                .0
        );
        sqlx::query("UPDATE mail_operations SET email_id='reserved-email' WHERE subject=$1")
            .bind(&subject)
            .execute(&mut *transaction)
            .await
            .unwrap();
        let native =
            json!({"accountId": "own", "notCreated": {"message": {"type": "forbiddenMailFrom"}}});
        assert!(
            settle_submission(
                &mut transaction,
                &key,
                "other-email",
                &json!({}),
                &native,
                |_| async { panic!("unexpected readback") }
            )
            .await
            .is_err()
        );
        let status: String =
            sqlx::query_scalar("SELECT status FROM mail_operations WHERE subject=$1")
                .bind(&subject)
                .fetch_one(&mut *transaction)
                .await
                .unwrap();
        assert_eq!(status, "pending");
        transaction.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn created_final_rejection_reads_submission_once_and_never_files_or_destroys_the_draft() {
        let Some(pool) = database().await else {
            return;
        };
        let mut transaction = pool.begin().await.unwrap();
        let subject = format!("submission-wire-{:016x}", rand::random::<u64>());
        let key = SendReservation {
            issuer: "https://example.org",
            subject: &subject,
            account: "mail",
            operation: "operation-00000001",
            hash: "hash",
            draft: "draft-1",
        };
        assert!(
            reserve_validated(&mut transaction, &key, async { Ok(()) })
                .await
                .unwrap()
                .0
        );
        sqlx::query("UPDATE mail_operations SET email_id='email' WHERE subject=$1")
            .bind(&subject)
            .execute(&mut *transaction)
            .await
            .unwrap();
        let source = source_draft("Retained draft");
        let (jmap, fixture, server) = filing_setup(FilingFixture {
            source: source.clone(),
            submission: json!({"id": "submission", "emailId": "email", "undoStatus": "final", "deliveryStatus": {
                "missing@example.org": {"delivered": "no", "smtpReply": "550 5.1.1 Unknown recipient", "displayed": "unknown"}
            }}),
            ..FilingFixture::default()
        }).await;
        let out = json!({"accountId": "mail", "created": {"message": {"id": "submission", "undoStatus": "final"}}});
        let envelope = json!({"rcptTo": [{"email": "missing@example.org"}]});
        let error = settle_submission(&mut transaction, &key, "email", &envelope, &out, |id| {
            submission_readback(&jmap, id)
        })
        .await
        .unwrap_err();
        assert_eq!(error.code(), "stalwart.rejected");
        let (status, submission, draft): (String, String, Option<String>) = sqlx::query_as(
            "SELECT status,submission_id,source_draft_id FROM mail_operations WHERE subject=$1",
        )
        .bind(&subject)
        .fetch_one(&mut *transaction)
        .await
        .unwrap();
        assert_eq!(status, "rejected");
        assert_eq!(submission, "submission");
        assert!(draft.is_none());
        {
            let fixture = fixture.lock().unwrap();
            assert_eq!(fixture.submission_gets.len(), 1);
            assert_eq!(fixture.sets.len(), 0);
            assert_eq!(fixture.destroyed.len(), 0);
            assert_eq!(fixture.source, source);
        }
        server.abort();
        let corrected = SendReservation {
            operation: "corrected-00000001",
            ..key
        };
        assert!(
            reserve_validated(&mut transaction, &corrected, async { Ok(()) })
                .await
                .unwrap()
                .0
        );
        transaction.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn created_rejection_cannot_release_a_changed_submission_binding() {
        let Some(pool) = database().await else {
            return;
        };
        let subject = format!("submission-cas-{:016x}", rand::random::<u64>());
        sqlx::query("INSERT INTO mail_operations (issuer,subject,account_id,operation_id,request_hash,source_draft_id,status,email_id) VALUES ('https://example.org',$1,'own','operation-00000001','hash','draft','pending','email')")
            .bind(&subject).execute(&pool).await.unwrap();
        let key = SendReservation {
            issuer: "https://example.org",
            subject: &subject,
            account: "own",
            operation: "operation-00000001",
            hash: "hash",
            draft: "draft",
        };
        let mut db = pool.acquire().await.unwrap();
        let out = json!({"accountId": "own", "created": {"message": {"id": "submission", "undoStatus": "final"}}});
        let envelope = json!({"rcptTo": [{"email": "missing@example.org"}]});
        let outcome = settle_submission(&mut db, &key, "email", &envelope, &out, |_| async {
            let known: String = sqlx::query_scalar("SELECT submission_id FROM mail_operations WHERE subject=$1").bind(&subject).fetch_one(&pool).await.unwrap();
            assert_eq!(known, "submission", "identity is committed before the readback begins");
            sqlx::query("UPDATE mail_operations SET submission_id='changed-submission' WHERE subject=$1").bind(&subject).execute(&pool).await.unwrap();
            Ok(json!({"accountId": "own", "state": "s1", "list": [{"id": "submission", "emailId": "email", "undoStatus": "final", "deliveryStatus": {
                "missing@example.org": {"delivered": "no", "smtpReply": "550 5.1.1 Unknown recipient", "displayed": "unknown"}
            }}]}))
        }).await;
        assert!(outcome.is_err());
        let (status, draft): (String, Option<String>) =
            sqlx::query_as("SELECT status,source_draft_id FROM mail_operations WHERE subject=$1")
                .bind(&subject)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "pending");
        assert_eq!(draft.as_deref(), Some("draft"));
        sqlx::query("DELETE FROM mail_operations WHERE subject=$1")
            .bind(&subject)
            .execute(&pool)
            .await
            .unwrap();
    }
    #[tokio::test]
    async fn preflight_rejection_allows_corrected_draft_and_terminal_rejection_releases_only_unsent_draft()
     {
        let Some(pool) = database().await else {
            return;
        };
        let mut transaction = pool.begin().await.unwrap();
        let subject = format!("mail-preflight-{:016x}", rand::random::<u64>());
        let key = SendReservation {
            issuer: "https://example.org",
            subject: &subject,
            account: "own-account",
            operation: "operation-00000001",
            hash: "hash",
            draft: "draft",
        };
        let rejected = reserve_validated(&mut transaction, &key, async {
            Err::<(), _>(AppError::NotFound("identity"))
        })
        .await;
        assert!(matches!(rejected, Err(AppError::NotFound("identity"))));
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM mail_operations WHERE subject=$1")
                .bind(&subject)
                .fetch_one(&mut *transaction)
                .await
                .unwrap();
        assert_eq!(
            count, 0,
            "preflight failure must not lock the draft or consume the key"
        );
        assert!(
            reserve_validated(&mut transaction, &key, async { Ok(()) })
                .await
                .unwrap()
                .0
        );
        assert!(
            !reserve_validated(&mut transaction, &key, async { Ok(()) })
                .await
                .unwrap()
                .0
        );
        assert_terminal_rejection(&mut transaction, &key).await;
        transaction.rollback().await.unwrap();
    }

    async fn assert_terminal_rejection(
        transaction: &mut Transaction<'_, Postgres>,
        key: &SendReservation<'_>,
    ) {
        sqlx::query(REJECT_SEND)
            .bind(key.issuer)
            .bind(key.subject)
            .bind(key.account)
            .bind(key.operation)
            .execute(&mut **transaction)
            .await
            .unwrap();
        let retry = SendReservation {
            operation: "operation-00000002",
            ..*key
        };
        assert!(
            reserve_validated(transaction, &retry, async { Ok(()) })
                .await
                .unwrap()
                .0
        );
        // A terminal operation key is never reused, even after its draft lock is released.
        assert!(
            !reserve_validated(transaction, key, async { Ok(()) })
                .await
                .unwrap()
                .0
        );
        let statuses: Vec<String> = sqlx::query_scalar(
            "SELECT status FROM mail_operations WHERE subject=$1 ORDER BY operation_id",
        )
        .bind(key.subject)
        .fetch_all(&mut **transaction)
        .await
        .unwrap();
        assert_eq!(statuses, ["rejected", "pending"]);
        sqlx::query("UPDATE mail_operations SET status='sent', submission_id='native-submission' WHERE subject=$1 AND operation_id=$2")
            .bind(key.subject).bind(retry.operation).execute(&mut **transaction).await.unwrap();
        assert_eq!(
            sqlx::query(REJECT_SEND)
                .bind(retry.issuer)
                .bind(retry.subject)
                .bind(retry.account)
                .bind(retry.operation)
                .execute(&mut **transaction)
                .await
                .unwrap()
                .rows_affected(),
            0,
            "confirmed submission must never release its draft lock"
        );
        let third = SendReservation {
            operation: "operation-00000003",
            ..*key
        };
        assert!(
            !reserve_validated(transaction, &third, async { Ok(()) })
                .await
                .unwrap()
                .0
        );
    }
    #[tokio::test]
    async fn send_reservation_survives_ambiguous_outcome_and_deduplicates_native_draft() {
        let Some(pool) = database().await else {
            return;
        };
        let mut transaction = pool.begin().await.unwrap();
        let actor = format!("mail-test-{:016x}", rand::random::<u64>());
        let reserve = |key: &str, draft: &str| {
            sqlx::query(RESERVE_SEND)
                .bind("https://example.org")
                .bind(actor.clone())
                .bind("own-account")
                .bind(key.to_owned())
                .bind("hash")
                .bind(draft.to_owned())
        };
        assert_eq!(
            reserve("operation-00000001", "draft-1")
                .execute(&mut *transaction)
                .await
                .unwrap()
                .rows_affected(),
            1
        );
        // A lost response leaves pending. Neither the same operation nor a fresh key sends again.
        assert_eq!(
            reserve("operation-00000001", "draft-1")
                .execute(&mut *transaction)
                .await
                .unwrap()
                .rows_affected(),
            0
        );
        assert_eq!(
            reserve("operation-00000002", "draft-1")
                .execute(&mut *transaction)
                .await
                .unwrap()
                .rows_affected(),
            0
        );
        let status: String =
            sqlx::query_scalar("SELECT status FROM mail_operations WHERE subject=$1")
                .bind(&actor)
                .fetch_one(&mut *transaction)
                .await
                .unwrap();
        assert_eq!(status, "pending");
        assert_eq!(
            reserve("operation-00000003", "draft-2")
                .execute(&mut *transaction)
                .await
                .unwrap()
                .rows_affected(),
            1
        );
        transaction.rollback().await.unwrap();
    }
    #[test]
    fn flag_and_copy_patches_preserve_other_native_properties() {
        let seen = MessageChange {
            action: MessageAction::Seen,
            folder_id: None,
        };
        assert_eq!(change_patch(&seen, None), json!({"keywords/$seen": true}));
        let copy = MessageChange {
            action: MessageAction::Copy,
            folder_id: Some("a/b~c".into()),
        };
        assert_eq!(
            change_patch(&copy, Some("a/b~c")),
            json!({"mailboxIds/a~1b~0c": true})
        );
    }
    #[test]
    fn operation_key_is_bounded_and_not_an_arbitrary_identifier() {
        assert!(valid_operation("01234567-89ab-cdef-0123-456789abcdef"));
        for key in ["", "short", "0123456789abcdef\n", "0123456789abcdef/other"] {
            assert!(!valid_operation(key));
        }
    }

    // ---- Confirmed filing against a loopback native boundary -------------------
    //
    // These exercise the canonical helpers directly. The mock models Stalwart's
    // collection-state contract: a conditional `ifInState` mutation is rejected with
    // `stateMismatch` once an unrelated writer has advanced the collection, while an
    // unconditional property patch on the operation's own message always succeeds.

    const SENT: &str = "sent-folder";
    const DRAFTS: &str = "drafts-folder";

    #[derive(Default)]
    struct FilingFixture {
        state: String,
        /// Reject any conditional (`ifInState`) mutation, as an advanced collection does.
        reject_conditional: bool,
        reject_filing: bool,
        /// Current server form of the source draft, or null when it is already gone.
        source: Value,
        sets: Vec<Value>,
        destroyed: Vec<String>,
        submission: Value,
        submission_gets: Vec<Value>,
    }

    type FilingShared = Arc<Mutex<FilingFixture>>;

    async fn filing_session(headers: HeaderMap) -> Json<Value> {
        bearer(&headers);
        Json(json!({
            "username": "person@example.com",
            "capabilities": { CORE: {}, MAIL: {}, SUBMISSION: {} },
            "primaryAccounts": { MAIL: "mail", SUBMISSION: "mail" },
            "accounts": { "mail": { "isPersonal": true, "accountCapabilities": { MAIL: {}, SUBMISSION: {} } } },
            "apiUrl": "/jmap/",
            "downloadUrl": "/blob/{accountId}/{blobId}/{name}?type={type}",
            "uploadUrl": "/upload/{accountId}/"
        }))
    }

    fn bearer(headers: &HeaderMap) {
        let authorization = headers.get("authorization").unwrap().to_str().unwrap();
        assert!(authorization.starts_with("Bearer "));
    }

    async fn filing_call(
        State(shared): State<FilingShared>,
        headers: HeaderMap,
        Json(request): Json<Value>,
    ) -> Json<Value> {
        bearer(&headers);
        let mut fixture = shared.lock().unwrap();
        let tuple = &request["methodCalls"][0];
        let method = tuple[0].as_str().unwrap();
        let args = &tuple[1];
        assert_eq!(
            args["accountId"], "mail",
            "native account is the bound personal one"
        );
        match method {
            "EmailSubmission/get" => {
                assert!(
                    request["using"]
                        .as_array()
                        .unwrap()
                        .contains(&json!(SUBMISSION))
                );
                assert_eq!(
                    args["properties"],
                    json!(["id", "emailId", "undoStatus", "deliveryStatus"])
                );
                assert_eq!(args["ids"], json!(["submission"]));
                fixture.submission_gets.push(args.clone());
                Json(
                    json!({"methodResponses": [[method, {"accountId": "mail", "state": "s1", "list": [fixture.submission], "notFound": []}, "0"]]}),
                )
            }
            "Email/get" => {
                let id = args["ids"][0].as_str().unwrap();
                let state = fixture.state.clone();
                let result = if fixture.source.is_null() {
                    json!({"accountId": "mail", "list": [], "notFound": [id], "state": state})
                } else {
                    json!({"accountId": "mail", "list": [fixture.source.clone()], "notFound": [], "state": state})
                };
                Json(json!({"methodResponses": [[method, result, "0"]]}))
            }
            "Email/set" => {
                fixture.sets.push(args.clone());
                if fixture.reject_filing && args["update"].is_object() {
                    return Json(
                        json!({"methodResponses": [["error", {"type": "serverFail"}, "0"]]}),
                    );
                }
                let required = args.get("ifInState").and_then(Value::as_str);
                let stale = fixture.reject_conditional
                    || required.is_some_and(|state| state != fixture.state);
                if stale && required.is_some() {
                    return Json(
                        json!({"methodResponses": [["error", {"type": "stateMismatch"}, "0"]]}),
                    );
                }
                let mut updated = serde_json::Map::new();
                if let Some(ids) = args["update"].as_object() {
                    for id in ids.keys() {
                        updated.insert(id.clone(), json!(null));
                    }
                }
                if let Some(ids) = args["destroy"].as_array() {
                    for id in ids {
                        fixture.destroyed.push(id.as_str().unwrap().to_owned());
                    }
                }
                Json(json!({"methodResponses": [[method, json!({
                    "accountId": "mail", "updated": updated, "destroyed": args.get("destroy").cloned().unwrap_or(json!([]))
                }), "0"]]}))
            }
            other => panic!("unexpected native method {other}"),
        }
    }

    async fn filing_setup(
        fixture: FilingFixture,
    ) -> (UserJmap, FilingShared, tokio::task::JoinHandle<()>) {
        let fixture = Arc::new(Mutex::new(fixture));
        let router = Router::new()
            .route("/jmap/session", get(filing_session))
            .route("/jmap/", post(filing_call))
            .with_state(fixture.clone());
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let transport = JmapTransport::for_test_http(&crate::config::JmapSettings {
            base_url: format!("http://{address}").parse().unwrap(),
            connect_to: None,
        })
        .unwrap();
        let jmap = transport.bind("synthetic").await.unwrap();
        (jmap, fixture, server)
    }

    fn source_draft(subject: &str) -> Value {
        json!({"id": "draft-1", "threadId": "thread-1", "subject": subject,
            "blobId": "blob-1", "mailboxIds": {DRAFTS: true},
            "keywords": {"$draft": true}, "bodyValues": {"t": {"value": "hi"}}})
    }

    /// An unrelated global collection change must not stop the operation's own message
    /// from being filed: the new message patch is unconditional and preserves other
    /// memberships, while the source is left in place when its removal cannot be proven.
    #[tokio::test]
    async fn filing_ignores_global_collection_state_and_never_destroys_without_validation() {
        let (jmap, fixture, server) = filing_setup(FilingFixture {
            state: "s1".into(),
            reject_conditional: true,
            source: source_draft("original"),
            ..FilingFixture::default()
        })
        .await;
        let snapshot = source_draft("original");
        let filed = confirm_filed(&jmap, "email-1", SENT, DRAFTS, "draft-1", &snapshot).await;
        assert!(
            !filed,
            "a rejected source removal keeps the honest filed=false"
        );
        let fixture = fixture.lock().unwrap();
        let update = fixture
            .sets
            .iter()
            .find(|set| set["update"]["email-1"].is_object())
            .expect("the new message must be filed");
        assert!(
            update.get("ifInState").is_none(),
            "filing the owned new message must not depend on the global collection state"
        );
        assert_eq!(update["update"]["email-1"]["keywords/$draft"], json!(null));
        assert_eq!(
            update["update"]["email-1"]["mailboxIds/sent-folder"],
            json!(true)
        );
        assert_eq!(
            update["update"]["email-1"]["mailboxIds/drafts-folder"],
            json!(null)
        );
        assert_eq!(
            update["update"]["email-1"]["mailboxIds"],
            json!(null),
            "the patch must not replace the whole mailbox map"
        );
        assert!(
            fixture.destroyed.is_empty(),
            "the source must not be destroyed when its removal was not confirmed"
        );
        drop(fixture);
        server.abort();
    }

    /// A changed source object must never be destroyed, even when the collection state
    /// itself is stable.
    #[tokio::test]
    async fn changed_source_is_preserved_and_marked_filed_false() {
        let (jmap, fixture, server) = filing_setup(FilingFixture {
            state: "s1".into(),
            reject_conditional: false,
            source: source_draft("edited after submission"),
            ..FilingFixture::default()
        })
        .await;
        let snapshot = source_draft("original");
        let filed = confirm_filed(&jmap, "email-1", SENT, DRAFTS, "draft-1", &snapshot).await;
        assert!(!filed);
        let fixture = fixture.lock().unwrap();
        assert!(
            fixture
                .sets
                .iter()
                .any(|set| set["update"]["email-1"].is_object()),
            "the confirmed message is still filed into Sent before cleanup is attempted"
        );
        assert!(
            fixture.destroyed.is_empty(),
            "a changed source is never destroyed"
        );
        assert!(
            fixture.sets.iter().all(|set| set.get("destroy").is_none()),
            "no destroy request may reference a source that changed"
        );
        drop(fixture);
        server.abort();
    }

    /// A fully matched source with a stable collection state is removed once and the
    /// operation is filed.
    #[tokio::test]
    async fn matched_source_is_removed_once_and_marks_filed_true() {
        let (jmap, fixture, server) = filing_setup(FilingFixture {
            state: "s1".into(),
            reject_conditional: false,
            source: source_draft("original"),
            ..FilingFixture::default()
        })
        .await;
        let snapshot = source_draft("original");
        let filed = confirm_filed(&jmap, "email-1", SENT, DRAFTS, "draft-1", &snapshot).await;
        assert!(filed);
        let fixture = fixture.lock().unwrap();
        assert_eq!(fixture.destroyed, ["draft-1"]);
        let destroys: Vec<_> = fixture
            .sets
            .iter()
            .filter(|set| set.get("destroy").is_some())
            .collect();
        assert_eq!(destroys.len(), 1, "the source is destroyed exactly once");
        assert_eq!(destroys[0]["ifInState"], json!("s1"));
        drop(fixture);
        server.abort();
    }

    /// A source already removed by an identical completed cleanup is not an error.
    #[tokio::test]
    async fn missing_source_is_treated_as_completed_cleanup() {
        let (jmap, fixture, server) = filing_setup(FilingFixture {
            state: "s1".into(),
            reject_conditional: false,
            source: Value::Null,
            ..FilingFixture::default()
        })
        .await;
        let snapshot = source_draft("original");
        let filed = confirm_filed(&jmap, "email-1", SENT, DRAFTS, "draft-1", &snapshot).await;
        assert!(filed, "a gone source means cleanup already completed");
        let fixture = fixture.lock().unwrap();
        assert_eq!(fixture.destroyed.len(), 0);
        drop(fixture);
        server.abort();
    }

    #[tokio::test]
    async fn failed_filing_stays_a_confirmed_send_and_never_attempts_source_destruction() {
        let snapshot = source_draft("original");
        let (jmap, fixture, server) = filing_setup(FilingFixture {
            state: "after-submission".into(),
            source: snapshot.clone(),
            reject_filing: true,
            ..FilingFixture::default()
        })
        .await;
        assert!(!confirm_filed(&jmap, "email-1", SENT, DRAFTS, "draft-1", &snapshot).await);
        let fixture = fixture.lock().unwrap();
        assert_eq!(fixture.sets.len(), 1);
        assert_eq!(fixture.destroyed.len(), 0);
        server.abort();
    }

    #[test]
    fn snapshot_comparison_ignores_only_the_collection_state_token() {
        let snapshot = json!({"id": "draft-1", "_native_state": "old", "subject": "x"});
        let moved = json!({"id": "draft-1", "_native_state": "new", "subject": "x"});
        assert!(source_unchanged(&snapshot, &moved));
        let edited = json!({"id": "draft-1", "_native_state": "new", "subject": "y"});
        assert!(!source_unchanged(&snapshot, &edited));
    }
}
