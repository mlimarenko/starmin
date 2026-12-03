//! Bounded mailbox cleanup: reviewed metadata, optimistic state checks, no body reads.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::post;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use utoipa::{OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, Operator};
use crate::error::{AppError, AppResult};
use crate::stalwart::{As, MAIL, UserSession};

const LIMIT: usize = 1000;
const BATCH: usize = 100;
/// Bound the explicit query scope independently of the global message limit.
const MAX_FOLDERS: usize = 100;
/// Bound a single explicit `folder_id` value in a selected cleanup, not the id count.
const MAX_ID_LEN: usize = 256;

pub(super) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/accounts/{id}/mail-cleanup/preview", post(preview))
        .route("/accounts/{id}/mail-cleanup/execute", post(execute))
}

#[derive(OpenApi)]
#[openapi(
    paths(preview, execute),
    components(schemas(
        CleanupSelection,
        CleanupAction,
        CleanupPreview,
        CleanupExecute,
        CleanupResult,
        CleanupFailure
    ))
)]
pub(super) struct Api;

/// No unrestricted mailbox-wide destruction: only trash can be permanently deleted.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum CleanupSelection {
    Older {
        folder_ids: Vec<String>,
        before: DateTime<Utc>,
    },
    Selected {
        folder_id: String,
        ids: Vec<String>,
    },
    Trash {},
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CleanupAction {
    MoveToTrash,
    DeletePermanently,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct CleanupPreview {
    selection: CleanupSelection,
    fingerprint: String,
    count: u32,
    /// Logical message bytes, not a claim about filesystem space reclaimed.
    bytes: u64,
    matched_total: u64,
    has_more: bool,
    protected_count: u32,
    action: CleanupAction,
    limit: u32,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CleanupExecute {
    selection: CleanupSelection,
    fingerprint: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct CleanupFailure {
    id: String,
    code: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct CleanupResult {
    action: CleanupAction,
    succeeded_ids: Vec<String>,
    failed: Vec<CleanupFailure>,
    not_attempted_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    id: String,
    size: u64,
    received_at: DateTime<Utc>,
    mailbox_ids: BTreeMap<String, bool>,
    keywords: BTreeMap<String, bool>,
}

struct Plan {
    session: UserSession,
    state: String,
    trash: String,
    sources: Vec<String>,
    rows: Vec<Metadata>,
    preview: CleanupPreview,
}

fn invalid() -> AppError {
    AppError::invalid("mail.cleanup_invalid", "invalid cleanup selection")
}

fn changed() -> AppError {
    AppError::conflict(
        "mail.cleanup_changed",
        "mailbox changed; prepare a new cleanup preview",
    )
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_LEN && !id.chars().any(char::is_whitespace)
}

impl CleanupSelection {
    fn authorize(&self, op: &Operator) -> AppResult<()> {
        op.require(Capability::ManageMail)?;
        match self {
            Self::Older { folder_ids, before } => {
                if folder_ids.is_empty()
                    || folder_ids.len() > MAX_FOLDERS
                    || folder_ids.iter().any(|id| !valid_id(id))
                    || folder_ids.iter().collect::<BTreeSet<_>>().len() != folder_ids.len()
                    || *before >= Utc::now()
                {
                    return Err(invalid());
                }
            }
            Self::Selected { folder_id, ids } => {
                op.require(Capability::ReadMail)?;
                let unique: BTreeSet<_> = ids.iter().collect();
                // Only an unbounded count was the cap: a mailbox-wide wipe is still
                // excluded because the caller must name a real folder and every id.
                if !valid_id(folder_id)
                    || ids.is_empty()
                    || unique.len() != ids.len()
                    || ids.iter().any(|id| !valid_id(id))
                {
                    return Err(invalid());
                }
            }
            Self::Trash {} => {}
        }
        Ok(())
    }

    fn sources(&self) -> Vec<String> {
        match self {
            Self::Older { folder_ids, .. } => folder_ids.clone(),
            Self::Selected { folder_id, .. } => vec![folder_id.clone()],
            Self::Trash {} => Vec::new(),
        }
    }
}

fn native_string(value: &Value, key: &str) -> AppResult<String> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| AppError::upstream(format!("cleanup response has no {key}")))
}

fn filter(selection: &CleanupSelection, trash: &str) -> Value {
    match selection {
        CleanupSelection::Older { folder_ids, before } => json!({"operator":"AND","conditions":[
            {"operator":"OR","conditions":folder_ids.iter().map(|id| json!({"inMailbox":id})).collect::<Vec<_>>()},
            {"before":before},
            {"operator":"NOT","conditions":[{"hasKeyword":"$draft"}]}
        ]}),
        CleanupSelection::Trash {} => json!({"operator":"AND","conditions":[
            {"inMailbox":trash},
            {"operator":"NOT","conditions":[{"inMailboxOtherThan":[trash]}]}
        ]}),
        CleanupSelection::Selected { .. } => json!({}),
    }
}

fn validate_sources(
    selection: &CleanupSelection,
    sources: &[String],
    trash: &str,
    folders: &[Value],
) -> AppResult<()> {
    for source in sources {
        let folder = folders
            .iter()
            .find(|folder| folder["id"].as_str() == Some(source))
            .ok_or_else(invalid)?;
        if source == trash
            || (matches!(selection, CleanupSelection::Older { .. })
                && matches!(folder["role"].as_str(), Some("drafts" | "sent" | "trash")))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn review_fingerprint(
    id: &str,
    op: &Operator,
    account: &str,
    states: (&str, &str),
    trash: &str,
    selection: &CleanupSelection,
    rows: &[Metadata],
) -> AppResult<String> {
    let snapshot = json!([
        id,
        op.user_id,
        op.delegation.as_ref().map(|d| d.token_id),
        account,
        states.0,
        states.1,
        trash,
        selection,
        rows
    ]);
    Ok(hex::encode(Sha256::digest(
        serde_json::to_vec(&snapshot).map_err(AppError::internal)?,
    )))
}

fn confirm_fingerprint(reviewed: &str, current: &str) -> AppResult<()> {
    if reviewed != current {
        return Err(changed());
    }
    Ok(())
}

async fn native(
    state: &AdminState,
    session: &UserSession,
    method: &str,
    args: Value,
) -> AppResult<Value> {
    let out = state
        .stalwart
        .call(
            As::Mailbox(&session.email),
            &[MAIL],
            vec![json!([method, args, "cleanup"])],
        )
        .await?;
    match out.as_slice() {
        [value] => Ok(value.clone()),
        _ => Err(AppError::upstream("unexpected cleanup response count")),
    }
}

async fn candidate_ids(
    state: &AdminState,
    session: &UserSession,
    selection: &CleanupSelection,
    trash: &str,
) -> AppResult<(Vec<String>, u64)> {
    if let CleanupSelection::Selected { ids, .. } = selection {
        return Ok((ids.clone(), ids.len() as u64));
    }
    let result = native(
        state,
        session,
        "Email/query",
        json!({"accountId":session.mail_account,
        "filter":filter(selection, trash),"sort":[{"property":"receivedAt","isAscending":true}],
        "limit":LIMIT,"calculateTotal":true}),
    )
    .await?;
    query_ids(&result)
}

fn query_ids(result: &Value) -> AppResult<(Vec<String>, u64)> {
    let ids: Vec<String> =
        serde_json::from_value(result["ids"].clone()).map_err(AppError::upstream)?;
    let total = result["total"]
        .as_u64()
        .filter(|total| *total >= ids.len() as u64)
        .ok_or_else(|| AppError::upstream("cleanup query has no trustworthy total"))?;
    if ids.len() > LIMIT
        || ids.iter().any(|id| !valid_id(id))
        || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
    {
        return Err(AppError::upstream("unexpected cleanup query ids"));
    }
    Ok((ids, total))
}

async fn metadata(
    state: &AdminState,
    session: &UserSession,
    ids: &[String],
) -> AppResult<(Vec<Metadata>, String)> {
    let mut rows = Vec::new();
    let mut email_state = None;
    // Even an empty preview obtains the native Email state, never inventing a sentinel.
    let chunks: Vec<&[String]> = if ids.is_empty() {
        vec![ids]
    } else {
        ids.chunks(BATCH).collect()
    };
    for chunk in chunks {
        let result = native(
            state,
            session,
            "Email/get",
            json!({"accountId":session.mail_account,
            "ids":chunk,"properties":["id","size","receivedAt","mailboxIds","keywords"]}),
        )
        .await?;
        let current_state = native_string(&result, "state")?;
        if email_state
            .as_ref()
            .is_some_and(|previous| previous != &current_state)
        {
            return Err(changed());
        }
        email_state = Some(current_state);
        let batch: Vec<Metadata> =
            serde_json::from_value(result["list"].clone()).map_err(AppError::upstream)?;
        let received: BTreeSet<_> = batch.iter().map(|row| &row.id).collect();
        if received != chunk.iter().collect() || batch.len() != chunk.len() {
            return Err(changed());
        }
        rows.extend(batch);
    }
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    Ok((
        rows,
        email_state.ok_or_else(|| AppError::upstream("missing cleanup Email state"))?,
    ))
}

fn eligible(selection: &CleanupSelection, trash: &str, row: &Metadata) -> AppResult<bool> {
    if row.mailbox_ids.is_empty() || row.mailbox_ids.values().any(|value| !value) {
        return Err(AppError::upstream(
            "invalid native message mailbox membership",
        ));
    }
    match selection {
        CleanupSelection::Trash {} => {
            if !row.mailbox_ids.contains_key(trash) {
                return Err(changed());
            }
            // Email/destroy removes every membership. Preserve messages still kept elsewhere.
            Ok(row.mailbox_ids.len() == 1)
        }
        CleanupSelection::Older { folder_ids, before } => {
            if !folder_ids.iter().any(|id| row.mailbox_ids.contains_key(id))
                || row.received_at >= *before
                || row.keywords.get("$draft") == Some(&true)
            {
                return Err(changed());
            }
            Ok(true)
        }
        CleanupSelection::Selected { folder_id, .. } => {
            if !row.mailbox_ids.contains_key(folder_id) {
                return Err(changed());
            }
            Ok(true)
        }
    }
}

async fn prepare(
    state: &AdminState,
    op: &Operator,
    id: &str,
    selection: CleanupSelection,
) -> AppResult<Plan> {
    let (_, session) = super::session_for(state, id).await?;
    let folders = native(
        state,
        &session,
        "Mailbox/get",
        json!({"accountId":session.mail_account,
        "ids":null,"properties":["id","role","totalEmails"]}),
    )
    .await?;
    let folder_state = native_string(&folders, "state")?;
    let list = folders["list"]
        .as_array()
        .ok_or_else(|| AppError::upstream("missing cleanup folders"))?;
    let trash: Vec<_> = list
        .iter()
        .filter(|folder| folder["role"] == "trash")
        .collect();
    let [trash] = trash.as_slice() else {
        return Err(AppError::conflict(
            "mail.trash_unavailable",
            "mailbox has no unique trash folder",
        ));
    };
    let trash_total = trash["totalEmails"]
        .as_u64()
        .ok_or_else(|| AppError::upstream("trash folder has no total"))?;
    let trash = native_string(trash, "id")?;
    let sources = selection.sources();
    validate_sources(&selection, &sources, &trash, list)?;
    let (ids, total) = candidate_ids(state, &session, &selection, &trash).await?;
    let (rows, email_state) = metadata(state, &session, &ids).await?;
    let fingerprint = review_fingerprint(
        id,
        op,
        &session.mail_account,
        (&folder_state, &email_state),
        &trash,
        &selection,
        &rows,
    )?;
    let mut selected = Vec::new();
    let mut protected = if matches!(selection, CleanupSelection::Trash {}) {
        super::saturate(trash_total.checked_sub(total).ok_or_else(changed)?)
    } else {
        0
    };
    for row in rows {
        if eligible(&selection, &trash, &row)? {
            selected.push(row);
        } else {
            protected += 1;
        }
    }
    let preview = build_preview(
        selection,
        fingerprint,
        &selected,
        total,
        ids.len(),
        protected,
    );
    Ok(Plan {
        session,
        state: email_state,
        trash,
        sources,
        rows: selected,
        preview,
    })
}

fn build_preview(
    selection: CleanupSelection,
    fingerprint: String,
    rows: &[Metadata],
    total: u64,
    queried: usize,
    protected: u32,
) -> CleanupPreview {
    let action = if matches!(selection, CleanupSelection::Trash {}) {
        CleanupAction::DeletePermanently
    } else {
        CleanupAction::MoveToTrash
    };
    let limit = match &selection {
        CleanupSelection::Selected { ids, .. } => ids.len(),
        _ => LIMIT,
    };
    CleanupPreview {
        selection,
        fingerprint,
        count: super::saturate(rows.len() as u64),
        bytes: rows.iter().map(|row| row.size).fold(0, u64::saturating_add),
        matched_total: total,
        has_more: total > queried as u64,
        protected_count: protected,
        action,
        limit: super::saturate(limit as u64),
    }
}

fn set_args(
    account: &str,
    sources: &[String],
    trash: &str,
    rows: &[Metadata],
    email_state: &str,
) -> Value {
    let mut args = json!({"accountId":account,"ifInState":email_state});
    if sources.is_empty() {
        args["destroy"] = json!(rows.iter().map(|row| &row.id).collect::<Vec<_>>());
    } else {
        let updates: BTreeMap<_, _> = rows
            .iter()
            .map(|row| {
                let mut folders = row.mailbox_ids.clone();
                for source in sources {
                    folders.remove(source);
                }
                folders.insert(trash.to_owned(), true);
                (row.id.clone(), json!({"mailboxIds":folders}))
            })
            .collect();
        args["update"] = json!(updates);
    }
    args
}

/// Record every id as confirmed success, explicit failure, unknown outcome or unattempted.
fn batch_result(
    rows: &[Metadata],
    response: &Value,
    moving: bool,
    result: &mut CleanupResult,
) -> AppResult<String> {
    let (success, errors) = if moving {
        ("updated", "notUpdated")
    } else {
        ("destroyed", "notDestroyed")
    };
    let successes: BTreeSet<String> = if moving {
        response[success]
            .as_object()
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default()
    } else {
        serde_json::from_value(response[success].clone()).unwrap_or_default()
    };
    for row in rows {
        let failed = response[errors].get(&row.id).is_some();
        if successes.contains(&row.id) && !failed {
            result.succeeded_ids.push(row.id.clone());
        } else {
            result.failed.push(CleanupFailure {
                id: row.id.clone(),
                code: if failed {
                    "mail.cleanup_failed"
                } else {
                    "mail.cleanup_unknown"
                }
                .to_owned(),
            });
        }
    }
    native_string(response, "newState")
}

async fn write_batch(
    state: &AdminState,
    op: &Operator,
    plan: &Plan,
    rows: &[Metadata],
    email_state: &str,
) -> AppResult<Value> {
    // Grant writers share this lock. A demotion between batches stops subsequent writes.
    let mut tx = state.db.begin().await?;
    crate::auth::lock_user_grants(&mut tx).await?;
    crate::auth::revalidate_authority(&mut tx, op, Capability::ManageMail).await?;
    if matches!(plan.preview.selection, CleanupSelection::Selected { .. }) {
        crate::auth::revalidate_authority(&mut tx, op, Capability::ReadMail).await?;
    }
    // A previous set's newState may include an unrelated concurrent change. Never
    // carry stale memberships into the next set merely because its state matches.
    let ids = rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
    let (current, current_state) = metadata(state, &plan.session, &ids).await?;
    reviewed_batch(rows, email_state, &current, &current_state)?;
    let response = native(
        state,
        &plan.session,
        "Email/set",
        set_args(
            &plan.session.mail_account,
            &plan.sources,
            &plan.trash,
            rows,
            email_state,
        ),
    )
    .await;
    tx.commit().await?;
    response
}

fn reviewed_batch(
    rows: &[Metadata],
    state: &str,
    current: &[Metadata],
    current_state: &str,
) -> AppResult<()> {
    if state != current_state || rows != current {
        return Err(changed());
    }
    Ok(())
}

async fn apply(state: &AdminState, op: &Operator, plan: &Plan) -> CleanupResult {
    let mut result = CleanupResult {
        action: plan.preview.action,
        succeeded_ids: Vec::new(),
        failed: Vec::new(),
        not_attempted_ids: Vec::new(),
    };
    let mut email_state = plan.state.clone();
    for (index, rows) in plan.rows.chunks(BATCH).enumerate() {
        let response = write_batch(state, op, plan, rows, &email_state).await;
        match response {
            Ok(response) => {
                if response["oldState"].as_str() != Some(&email_state) {
                    result.failed.extend(rows.iter().map(|row| CleanupFailure {
                        id: row.id.clone(),
                        code: "mail.cleanup_unknown".to_owned(),
                    }));
                    result.not_attempted_ids.extend(
                        plan.rows
                            .iter()
                            .skip((index + 1) * BATCH)
                            .map(|row| row.id.clone()),
                    );
                    break;
                }
                let next = batch_result(rows, &response, !plan.sources.is_empty(), &mut result);
                if next.is_err() || !result.failed.is_empty() {
                    result.not_attempted_ids.extend(
                        plan.rows
                            .iter()
                            .skip((index + 1) * BATCH)
                            .map(|row| row.id.clone()),
                    );
                    break;
                }
                email_state = next.expect("new state was checked");
            }
            Err(AppError::Forbidden | AppError::Conflict { .. }) => {
                result.not_attempted_ids.extend(
                    plan.rows
                        .iter()
                        .skip(index * BATCH)
                        .map(|row| row.id.clone()),
                );
                break;
            }
            Err(_) => {
                // A transport failure may happen after mutation. Never automatically retry it.
                result.failed.extend(rows.iter().map(|row| CleanupFailure {
                    id: row.id.clone(),
                    code: "mail.cleanup_unknown".to_owned(),
                }));
                result.not_attempted_ids.extend(
                    plan.rows
                        .iter()
                        .skip((index + 1) * BATCH)
                        .map(|row| row.id.clone()),
                );
                break;
            }
        }
    }
    result
}

#[utoipa::path(post, path = "/accounts/{id}/mail-cleanup/preview", tag = "mail", operation_id = "cleanupPreview",
    params(("id" = String, Path)), request_body = CleanupSelection,
    responses((status = 200, body = CleanupPreview), (status = 400), (status = 403), (status = 409)))]
async fn preview(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Json(selection): Json<CleanupSelection>,
) -> AppResult<Json<CleanupPreview>> {
    selection.authorize(&op)?;
    audit::run(
        &state.db,
        &op,
        "mail.cleanup.preview",
        &id,
        json!({"selection":selection}),
        async { Ok(Json(prepare(&state, &op, &id, selection).await?.preview)) },
    )
    .await
}

#[utoipa::path(post, path = "/accounts/{id}/mail-cleanup/execute", tag = "mail", operation_id = "cleanupExecute",
    params(("id" = String, Path)), request_body = CleanupExecute,
    responses((status = 200, body = CleanupResult), (status = 400), (status = 403), (status = 409)))]
async fn execute(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Json(request): Json<CleanupExecute>,
) -> AppResult<Json<CleanupResult>> {
    request.selection.authorize(&op)?;
    if request.fingerprint.len() != 64
        || !request
            .fingerprint
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(invalid());
    }
    let result = audit::run(
        &state.db,
        &op,
        "mail.cleanup.execute",
        &id,
        json!({"selection":request.selection,"fingerprint":request.fingerprint}),
        async {
            let plan = prepare(&state, &op, &id, request.selection).await?;
            confirm_fingerprint(&request.fingerprint, &plan.preview.fingerprint)?;
            if plan.rows.is_empty() {
                return Err(invalid());
            }
            let result = apply(&state, &op, &plan).await;
            state.directory.invalidate().await;
            Ok(result)
        },
    )
    .await?;
    audit::run(
        &state.db,
        &op,
        "mail.cleanup.result",
        &id,
        serde_json::to_value(&result).map_err(AppError::internal)?,
        async { Ok(Json(result)) },
    )
    .await
}

#[cfg(test)]
mod tests;
