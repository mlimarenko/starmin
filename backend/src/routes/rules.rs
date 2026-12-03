//! Delivery rules of a mailbox, stored as its own Sieve script.
//!
//! The model is rendered and parsed by [`crate::sieve`]; here it is read and written through
//! JMAP on behalf of the mailbox (capability `urn:ietf:params:jmap:sieve`). The panel owns the
//! script named `starmin`; another active script is shown read-only until the operator
//! confirms replacing it.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, Operator};
use crate::directory::{Domains, addresses_of};
use crate::error::{AppError, AppResult};
use crate::routes::accounts;
use crate::sieve::{
    AutoReply, DeliveryCondition, DeliveryRules, ForwardWindow, SCRIPT_NAME, decode_marker,
};
use crate::stalwart::{As, SIEVE, UserSession};

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new().route(
        "/accounts/{id}/rules",
        get(get_rules).put(put_rules).delete(delete_rules),
    )
}

#[derive(OpenApi)]
#[openapi(
    paths(get_rules, put_rules, delete_rules),
    components(schemas(RulesView, DeliveryRules, DeliveryCondition, ForwardWindow, AutoReply))
)]
pub(crate) struct Api;

/// The rules of a mailbox and whether the panel manages its active script.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct RulesView {
    /// Fixed UTC offset for newly created date windows; existing rules retain their own offset.
    pub(crate) default_utc_offset: String,
    /// The panel's model; absent when there is none or another script is active.
    pub(crate) rules: Option<DeliveryRules>,
    /// The active script belongs to the panel (or there is none).
    pub(crate) managed: bool,
    /// Name of the active script the panel does not own, if any.
    pub(crate) other_active_script: Option<String>,
    /// Text of that script, to show it read-only.
    pub(crate) script: Option<String>,
}

/// A mailbox resolved from an account id.
struct Mailbox {
    email: String,
    addresses: Vec<String>,
}

async fn resolve_mailbox(state: &AdminState, id: &str) -> AppResult<Mailbox> {
    let account = accounts::fetch(state, id).await?;
    let email = account["emailAddress"]
        .as_str()
        .ok_or(AppError::NotFound("mailbox"))?
        .to_lowercase();
    let domains: Domains = state.directory.domains(&state.stalwart).await?;
    Ok(Mailbox {
        addresses: addresses_of(&account, &domains),
        email,
    })
}

/// `SieveScript/get` with all scripts of the mailbox, plus its JMAP session.
async fn load_scripts(state: &AdminState, email: &str) -> AppResult<(UserSession, Vec<Value>)> {
    let session = state.stalwart.user_session(email).await?;
    let mut out = state
        .stalwart
        .call(
            As::Mailbox(email),
            &[SIEVE],
            vec![json!(["SieveScript/get", { "accountId": session.sieve_account }, "0"])],
        )
        .await?;
    let response = out.remove(0);
    Ok((
        session,
        response["list"].as_array().cloned().unwrap_or_default(),
    ))
}

/// Download a script's blob and decode it as UTF-8 Sieve text.
async fn script_text(
    state: &AdminState,
    session: &UserSession,
    blob_id: &str,
) -> AppResult<String> {
    let response = state
        .stalwart
        .download(
            session,
            &session.sieve_account,
            blob_id,
            "script.sieve",
            "application/sieve",
        )
        .await?;
    let bytes = response.bytes().await.map_err(AppError::upstream)?;
    String::from_utf8(bytes.to_vec()).map_err(AppError::upstream)
}

fn is_active(script: &Value) -> bool {
    script["isActive"] == Value::Bool(true)
}

fn is_panel(script: &Value) -> bool {
    script["name"].as_str() == Some(SCRIPT_NAME)
}

async fn view(state: &AdminState, email: &str) -> AppResult<RulesView> {
    let (session, scripts) = load_scripts(state, email).await?;
    let foreign = scripts.iter().find(|s| is_active(s) && !is_panel(s));
    if let Some(script) = foreign {
        let text = script_text(
            state,
            &session,
            script["blobId"].as_str().unwrap_or_default(),
        )
        .await?;
        return Ok(RulesView {
            default_utc_offset: state.settings.rules.default_utc_offset.clone(),
            rules: None,
            managed: false,
            other_active_script: script["name"].as_str().map(str::to_owned),
            script: Some(text),
        });
    }
    let rules = match scripts.iter().find(|s| is_panel(s)) {
        Some(script) => {
            let text = script_text(
                state,
                &session,
                script["blobId"].as_str().unwrap_or_default(),
            )
            .await?;
            decode_marker(&text)
        }
        None => None,
    };
    Ok(RulesView {
        default_utc_offset: state.settings.rules.default_utc_offset.clone(),
        rules,
        managed: true,
        other_active_script: None,
        script: None,
    })
}

/// The rules of a mailbox and whether the panel manages its active script.
#[utoipa::path(get, path = "/api/v1/accounts/{id}/rules", tag = "rules",
    params(("id" = String, Path)),
    responses((status = 200, body = RulesView), (status = 404)))]
pub(crate) async fn get_rules(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<RulesView>> {
    op.require(Capability::ViewRules)?;
    let mailbox = resolve_mailbox(&state, &id).await?;
    Ok(Json(view(&state, &mailbox.email).await?))
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct SaveQuery {
    /// Replace the active script the panel does not own.
    #[serde(default)]
    pub(crate) replace_active: bool,
}

/// Write the rules and activate the panel's script.
#[utoipa::path(put, path = "/api/v1/accounts/{id}/rules", tag = "rules",
    params(("id" = String, Path), SaveQuery),
    request_body = DeliveryRules,
    responses((status = 200, body = RulesView), (status = 400), (status = 409)))]
pub(crate) async fn put_rules(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Query(q): Query<SaveQuery>,
    Json(body): Json<Value>,
) -> AppResult<Json<RulesView>> {
    op.require(Capability::ManageRules)?;
    let mut rules = DeliveryRules::from_request(body, &state.settings.rules.default_utc_offset)?;
    let mailbox = resolve_mailbox(&state, &id).await?;
    rules.validate(&mailbox.addresses)?;
    let (session, scripts) = load_scripts(&state, &mailbox.email).await?;
    let foreign_active = scripts.iter().any(|s| is_active(s) && !is_panel(s));
    if foreign_active && !q.replace_active {
        return Err(AppError::conflict(
            "rules.foreign_script",
            "another Sieve script is active; retry with replace_active=true to replace it",
        ));
    }
    let details = serde_json::to_value(&rules).map_err(AppError::internal)?;
    audit::run(
        &state.db,
        &op,
        "rules.update",
        &mailbox.email,
        details,
        async {
            let text = rules.render(&mailbox.email, &mailbox.addresses);
            let blob = state
                .stalwart
                .upload(
                    &session,
                    &session.sieve_account,
                    "application/sieve",
                    text.into_bytes(),
                )
                .await?;
            validate_script(&state, &mailbox.email, &session, &blob).await?;
            let panel = scripts.iter().find(|s| is_panel(s));
            let args = match panel {
                Some(script) => {
                    let id = script["id"].as_str().unwrap_or_default();
                    json!({
                        "accountId": session.sieve_account,
                        "update": { (id): { "blobId": blob } },
                        "onSuccessActivateScript": id,
                    })
                }
                None => json!({
                    "accountId": session.sieve_account,
                    "create": { "new": { "name": SCRIPT_NAME, "blobId": blob } },
                    // A reference to a creation is the creation id prefixed with `#`.
                    "onSuccessActivateScript": "#new",
                }),
            };
            sieve_set(&state, &mailbox.email, args).await?;
            Ok(Json(view(&state, &mailbox.email).await?))
        },
    )
    .await
}

/// Remove the panel's script.
#[utoipa::path(delete, path = "/api/v1/accounts/{id}/rules", tag = "rules",
    params(("id" = String, Path)),
    responses((status = 204)))]
pub(crate) async fn delete_rules(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    op.require(Capability::ManageRules)?;
    let mailbox = resolve_mailbox(&state, &id).await?;
    let (session, scripts) = load_scripts(&state, &mailbox.email).await?;
    let panel = scripts.iter().find(|s| is_panel(s)).cloned();
    let model = match &panel {
        Some(script) => {
            let text = script_text(
                &state,
                &session,
                script["blobId"].as_str().unwrap_or_default(),
            )
            .await?;
            decode_marker(&text)
        }
        None => None,
    };
    let details = serde_json::to_value(&model).map_err(AppError::internal)?;
    audit::run(&state.db, &op, "rules.delete", &mailbox.email, details, async {
        if let Some(script) = &panel {
            let script_id = script["id"].as_str().unwrap_or_default();
            if is_active(script) {
                // An active script must be deactivated in a separate call before destruction.
                sieve_set(
                    &state,
                    &mailbox.email,
                    json!({ "accountId": session.sieve_account, "onSuccessDeactivateScript": true }),
                )
                .await?;
            }
            sieve_set(
                &state,
                &mailbox.email,
                json!({ "accountId": session.sieve_account, "destroy": [script_id] }),
            )
            .await?;
        }
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

/// `SieveScript/set`, turning a rejected change into an error.
async fn sieve_set(state: &AdminState, email: &str, args: Value) -> AppResult<()> {
    let mut out = state
        .stalwart
        .call(
            As::Mailbox(email),
            &[SIEVE],
            vec![json!(["SieveScript/set", args, "0"])],
        )
        .await?;
    crate::stalwart::check_set(&args, &out.remove(0))
}

/// Best-effort pre-check of the rendered script with `SieveScript/validate`: a server that
/// does not implement the method (or is unreachable) must not block a save the set call can
/// still perform.
async fn validate_script(
    state: &AdminState,
    email: &str,
    session: &UserSession,
    blob_id: &str,
) -> AppResult<()> {
    let args = json!([
        "SieveScript/validate",
        { "accountId": session.sieve_account, "blobId": blob_id },
        "0"
    ]);
    let Ok(mut out) = state
        .stalwart
        .call(As::Mailbox(email), &[SIEVE], vec![args])
        .await
    else {
        return Ok(());
    };
    if let Some(error) = out.remove(0)["error"].as_object() {
        let description = error
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("invalid Sieve script");
        return Err(AppError::invalid(
            "rules.invalid_script",
            format!("Stalwart rejected the script: {description}"),
        ));
    }
    Ok(())
}
