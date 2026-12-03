//! Personal delivery rules of the signed-in user, stored as the mailbox's own Stalwart Sieve
//! script.
//!
//! The script's shape is owned by [`crate::sieve`]; this module only reads and writes it through
//! the personal JMAP account with the `urn:ietf:params:jmap:sieve` capability. The account id is
//! injected by [`crate::jmap::UserJmap`] from the authenticated session, never from the request.
//!
//! Ownership is by canonical marker content, not by name: a script is the panel's only when its
//! first line is the panel marker (see [`crate::sieve::decode_marker`]). A hand-written script
//! that merely shares [`SCRIPT_NAME`] is foreign and is never overwritten, deactivated or
//! destroyed by a save or a delete. Every write passes `ifInState` from the state the read
//! observed, so an activation that happens between the read and the write is not clobbered.
//! The rendered blob must pass `SieveScript/validate` before any activation; a validate that is
//! unavailable, fails or returns a malformed reply aborts the write.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, OpenApi, ToSchema};

use crate::app::UserState;
use crate::audit;
use crate::auth::user::User;
use crate::directory::validate_address;
use crate::error::{AppError, AppResult};
use crate::jmap::{SIEVE, SUBMISSION};
use crate::sieve::{
    AutoReply, DeliveryCondition, DeliveryRules, ForwardWindow, SCRIPT_NAME, decode_marker,
};

pub(crate) fn router() -> Router<Arc<UserState>> {
    Router::new().route("/rules", get(get_rules).put(put_rules).delete(delete_rules))
}

#[derive(OpenApi)]
#[openapi(
    paths(get_rules, put_rules, delete_rules),
    components(schemas(RulesView, DeliveryRules, DeliveryCondition, ForwardWindow, AutoReply))
)]
pub(crate) struct Api;

/// The user's rules and whether the panel manages their active Sieve script.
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
    /// Text of that foreign script, to show it read-only.
    pub(crate) script: Option<String>,
}

/// The panel's model for a script only when its name is the panel's *and* its content carries
/// the canonical marker. A hand-written script named `starmin` yields `None` and is foreign.
fn panel_model(name: &str, content: &str) -> Option<DeliveryRules> {
    if name == SCRIPT_NAME {
        decode_marker(content)
    } else {
        None
    }
}

/// `SieveScript/get` with all scripts of the personal Sieve account and its state.
struct ScriptSet {
    state: Option<String>,
    scripts: Vec<Value>,
}

async fn load_scripts(user: &User) -> AppResult<ScriptSet> {
    let out = user.jmap.call(SIEVE, "SieveScript/get", json!({})).await?;
    Ok(ScriptSet {
        state: Some(
            out["state"]
                .as_str()
                .ok_or_else(|| AppError::upstream("Sieve response has no state"))?
                .to_owned(),
        ),
        scripts: out["list"].as_array().cloned().unwrap_or_default(),
    })
}

/// Download a script's blob and decode it as UTF-8 Sieve text.
async fn script_text(user: &User, blob_id: &str) -> AppResult<String> {
    let bytes = user
        .jmap
        .download(
            SIEVE,
            blob_id,
            "script.sieve",
            "application/sieve",
            crate::jmap::MAX_BLOB,
        )
        .await?;
    String::from_utf8(bytes).map_err(AppError::upstream)
}

fn is_active(script: &Value) -> bool {
    script["isActive"] == Value::Bool(true)
}

/// What the current native state contains, judged by content.
struct Classified {
    state: Option<String>,
    /// The panel's own script, if any.
    panel_id: Option<String>,
    panel_model: Option<DeliveryRules>,
    panel_active: bool,
    /// A script that reuses the panel's name without the marker: never updated, never hidden.
    collision: Option<Value>,
    /// The active script when the panel does not own it: `(name, text)`.
    foreign_active: Option<(String, String)>,
}

async fn classify(user: &User) -> AppResult<Classified> {
    let set = load_scripts(user).await?;
    let mut panel_id = None;
    let mut model = None;
    let mut panel_active = false;
    let mut collision = None;
    for script in &set.scripts {
        if script["name"].as_str() != Some(SCRIPT_NAME) {
            continue;
        }
        let text = script_text(user, script["blobId"].as_str().unwrap_or_default()).await?;
        match panel_model(script["name"].as_str().unwrap_or_default(), &text) {
            Some(parsed) if panel_id.is_none() => {
                panel_id = Some(script["id"].as_str().unwrap_or_default().to_owned());
                model = Some(parsed);
                panel_active = is_active(script);
            }
            None if collision.is_none() => collision = Some(script.clone()),
            Some(_) | None => {}
        }
    }
    let mut foreign_active = None;
    if let Some(active) = set.scripts.iter().find(|script| is_active(script))
        && panel_id.as_deref() != Some(active["id"].as_str().unwrap_or_default())
    {
        let text = script_text(user, active["blobId"].as_str().unwrap_or_default()).await?;
        foreign_active = Some((active["name"].as_str().unwrap_or_default().to_owned(), text));
    }
    Ok(Classified {
        state: set.state,
        panel_id,
        panel_model: model,
        panel_active,
        collision,
        foreign_active,
    })
}

async fn view(user: &User, default_offset: &str) -> AppResult<RulesView> {
    let classified = classify(user).await?;
    if let Some((name, text)) = classified.foreign_active {
        return Ok(RulesView {
            default_utc_offset: default_offset.to_owned(),
            rules: None,
            managed: false,
            other_active_script: Some(name),
            script: Some(text),
        });
    }
    Ok(RulesView {
        default_utc_offset: default_offset.to_owned(),
        rules: classified.panel_model,
        managed: true,
        other_active_script: None,
        script: None,
    })
}

/// The user's own native sending addresses, from `Identity/get` through the personal submission
/// account. Never the session username (a name, not an address) and never a service client.
async fn own_addresses(user: &User) -> AppResult<Vec<String>> {
    let out = user
        .jmap
        .call(SUBMISSION, "Identity/get", json!({ "ids": null }))
        .await?;
    let mut own: Vec<String> = Vec::new();
    for identity in out["list"].as_array().into_iter().flatten() {
        let Some(email) = identity["email"].as_str() else {
            continue;
        };
        if let Ok(address) = validate_address(email)
            && !own
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&address))
        {
            own.push(address);
        }
    }
    if own.is_empty() {
        // Without a native identity there is no authority to validate forwarding loops against.
        return Err(AppError::Forbidden);
    }
    Ok(own)
}

/// Bounded, non-private audit metadata: counts and flags, never forward recipients or reply text.
fn rules_metadata(rules: &DeliveryRules) -> Value {
    json!({
        "keep_copy": rules.keep_copy,
        "forward_count": rules.forward_to.len(),
        "blocked_extension_count": rules.blocked_attachment_extensions.len(),
        "quarantine_spam": rules.quarantine_spam,
        "has_condition": rules.condition.is_some(),
        "has_forward_window": rules.forward_window.is_some(),
        "has_auto_reply": rules.auto_reply.is_some(),
    })
}

/// The user's delivery rules and whether the panel manages their active script.
#[utoipa::path(get, path = "/api/v1/rules", operation_id = "user_rules_get", tag = "personal rules",
    responses((status = 200, body = RulesView)))]
async fn get_rules(State(state): State<Arc<UserState>>, user: User) -> AppResult<Json<RulesView>> {
    Ok(Json(
        view(&user, &state.settings.rules.default_utc_offset).await?,
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct SaveQuery {
    /// Replace the active script the panel does not own.
    #[serde(default)]
    pub(crate) replace_active: bool,
}

/// Write the rules and activate the panel's script, validating before activation.
#[utoipa::path(put, path = "/api/v1/rules", operation_id = "user_rules_put", tag = "personal rules",
    params(SaveQuery), request_body = DeliveryRules,
    responses((status = 200, body = RulesView), (status = 400), (status = 409)))]
async fn put_rules(
    State(state): State<Arc<UserState>>,
    user: User,
    Query(query): Query<SaveQuery>,
    Json(body): Json<Value>,
) -> AppResult<Json<RulesView>> {
    let mut rules = DeliveryRules::from_request(body, &state.settings.rules.default_utc_offset)?;
    let own = own_addresses(&user).await?;
    rules.validate(&own)?;
    let classified = classify(&user).await?;
    if classified.collision.is_some() {
        return Err(AppError::conflict(
            "rules.foreign_script",
            "a foreign script uses the managed script name; rename it in the native client before saving",
        ));
    }
    let blocked = classified.foreign_active.is_some();
    if blocked && !query.replace_active {
        return Err(AppError::conflict(
            "rules.foreign_script",
            "a Sieve script the panel does not own is present; retry with replace_active=true to replace it",
        ));
    }
    let details = rules_metadata(&rules);
    audit::run(
        &state.db,
        &user,
        "rules.update",
        user.jmap.account(SIEVE)?,
        details,
        async {
            let text = rules.render(&own[0], &own);
            let blob = user
                .jmap
                .upload(SIEVE, text.into_bytes(), "application/sieve")
                .await?;
            let blob_id = blob["blobId"]
                .as_str()
                .ok_or_else(|| AppError::upstream("upload response has no blobId"))?
                .to_owned();
            // The exact blob must compile natively before it can be activated.
            validate_script(&user, &blob_id).await?;

            let native_state = classified.state.clone();

            let args = match &classified.panel_id {
                Some(id) => with_state(
                    json!({
                        "update": { (id): { "blobId": blob_id } },
                        "onSuccessActivateScript": id,
                    }),
                    native_state.as_deref(),
                ),
                None => with_state(
                    json!({
                        "create": { "new": { "name": SCRIPT_NAME, "blobId": blob_id } },
                        // A reference to a creation is the creation id prefixed with `#`.
                        "onSuccessActivateScript": "#new",
                    }),
                    native_state.as_deref(),
                ),
            };
            sieve_set(&user, args).await?;
            Ok(Json(
                view(&user, &state.settings.rules.default_utc_offset).await?,
            ))
        },
    )
    .await
}

/// Remove the panel's own script. A foreign active script is never deactivated or destroyed.
#[utoipa::path(delete, path = "/api/v1/rules", operation_id = "user_rules_delete", tag = "personal rules",
    responses((status = 204)))]
async fn delete_rules(State(state): State<Arc<UserState>>, user: User) -> AppResult<StatusCode> {
    let classified = classify(&user).await?;
    let details = match &classified.panel_model {
        Some(model) => json!({ "existed": true, "metadata": rules_metadata(model) }),
        None => json!({ "existed": false }),
    };
    // `native_state` names the JMAP state string; `state` stays the application state above.
    let mut native_state = classified.state.clone();
    audit::run(
        &state.db,
        &user,
        "rules.delete",
        user.jmap.account(SIEVE)?,
        details,
        async {
            if let Some(id) = &classified.panel_id {
                // Deactivate only when the panel's own script is the active one.
                if classified.panel_active {
                    let out = sieve_set(
                        &user,
                        with_state(
                            json!({ "onSuccessDeactivateScript": true }),
                            native_state.as_deref(),
                        ),
                    )
                    .await?;
                    native_state = new_state(&out).or(native_state);
                }
                sieve_set(
                    &user,
                    with_state(json!({ "destroy": [id] }), native_state.as_deref()),
                )
                .await?;
            }
            Ok(StatusCode::NO_CONTENT)
        },
    )
    .await
}

/// `SieveScript/set`, turning a rejected change into an error and returning its response.
async fn sieve_set(user: &User, args: Value) -> AppResult<Value> {
    let out = user
        .jmap
        .call(SIEVE, "SieveScript/set", args.clone())
        .await?;
    crate::stalwart::check_set(&args, &out)?;
    Ok(out)
}

fn with_state(mut args: Value, state: Option<&str>) -> Value {
    if let Some(state) = state.filter(|value| !value.is_empty()) {
        args["ifInState"] = json!(state);
    }
    args
}

fn new_state(out: &Value) -> Option<String> {
    out["newState"].as_str().map(str::to_owned)
}

/// Compile the rendered blob with `SieveScript/validate`. It must be available and must accept
/// the blob: a missing method, a transport failure or a malformed reply all abort the write, so
/// activation never follows an unverified script.
async fn validate_script(user: &User, blob_id: &str) -> AppResult<()> {
    let out = user
        .jmap
        .call(SIEVE, "SieveScript/validate", json!({ "blobId": blob_id }))
        .await?;
    validate_reply(&out)
}

/// The pinned native schema carries no skip attribute, so a successful validation serializes an
/// explicit `error: null`; an absent key is a malformed reply, not a success.
fn validate_reply(out: &Value) -> AppResult<()> {
    if !out.is_object() {
        return Err(AppError::upstream(
            "SieveScript/validate returned a malformed reply",
        ));
    }
    match out.get("error") {
        Some(Value::Null) => Ok(()),
        Some(error) => Err(rejected_script(error)),
        None => Err(AppError::upstream(
            "SieveScript/validate reply is missing `error`",
        )),
    }
}

fn rejected_script(error: &Value) -> AppError {
    let description = error
        .get("description")
        .and_then(Value::as_str)
        .or_else(|| error.as_str())
        .unwrap_or("invalid Sieve script");
    AppError::invalid(
        "rules.invalid_script",
        format!("Stalwart rejected the script: {description}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker_content() -> String {
        DeliveryRules {
            keep_copy: true,
            ..DeliveryRules::default()
        }
        .render("primary@example.org", &["primary@example.org".to_owned()])
    }

    #[test]
    fn ownership_requires_the_canonical_marker_not_just_the_name() {
        let panel = marker_content();
        assert!(panel_model(SCRIPT_NAME, &panel).is_some());
        // A hand-written script that reuses the panel name stays foreign.
        assert!(panel_model(SCRIPT_NAME, "require [\"fileinto\"];\nkeep;\n").is_none());
        // The marker under another name is not the panel's either.
        assert!(panel_model("other", &panel).is_none());
    }

    #[test]
    fn validate_reply_accepts_only_an_explicit_native_null() {
        // The pinned native success shape: `error` is present and null.
        assert!(validate_reply(&json!({ "accountId": "a", "error": null })).is_ok());
    }

    #[test]
    fn validate_reply_rejects_missing_malformed_and_non_null_results() {
        let missing = validate_reply(&json!({ "accountId": "a" })).unwrap_err();
        assert_eq!(missing.code(), "stalwart.unavailable");
        let malformed = validate_reply(&json!("not-an-object")).unwrap_err();
        assert_eq!(malformed.code(), "stalwart.unavailable");
        let object =
            validate_reply(&json!({ "error": { "description": "bad syntax" } })).unwrap_err();
        assert_eq!(object.code(), "rules.invalid_script");
        assert!(object.to_string().contains("bad syntax"));
        let string = validate_reply(&json!({ "error": "unsupported extension" })).unwrap_err();
        assert_eq!(string.code(), "rules.invalid_script");
        assert!(string.to_string().contains("unsupported extension"));
    }

    #[test]
    fn audit_metadata_is_bounded_and_carries_no_private_values() {
        let rules = DeliveryRules {
            keep_copy: false,
            forward_to: vec!["private-target@example.org".to_owned()],
            blocked_attachment_extensions: vec!["exe".to_owned()],
            quarantine_spam: true,
            forward_window: None,
            condition: None,
            auto_reply: Some(AutoReply {
                subject: "private subject".to_owned(),
                body: "private reply body".to_owned(),
                from: None,
                start_date: None,
                end_date: None,
                utc_offset: "+0000".to_owned(),
                interval_days: 0,
                extra_addresses: Vec::new(),
            }),
        };
        let metadata = rules_metadata(&rules);
        let encoded = metadata.to_string();
        assert!(!encoded.contains("private-target@example.org"));
        assert!(!encoded.contains("private subject"));
        assert!(!encoded.contains("private reply body"));
        assert_eq!(metadata["forward_count"], 1);
        assert_eq!(metadata["blocked_extension_count"], 1);
        assert_eq!(metadata["has_auto_reply"], true);
    }

    #[test]
    fn state_guards_are_attached_only_when_a_state_is_known() {
        let guarded = with_state(json!({ "destroy": ["a"] }), Some("S1"));
        assert_eq!(guarded["ifInState"], "S1");
        let unguarded = with_state(json!({ "destroy": ["a"] }), None);
        assert!(unguarded.get("ifInState").is_none());
        let empty = with_state(json!({ "destroy": ["a"] }), Some(""));
        assert!(empty.get("ifInState").is_none());
        assert_eq!(
            new_state(&json!({ "newState": "S2" })).as_deref(),
            Some("S2")
        );
        assert_eq!(new_state(&json!({})), None);
    }
}
