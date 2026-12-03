//! Types and boundary validation for native mailing-list admission.
//!
//! The native system script and RCPT attachment are the sole policy store.

mod compiler;
mod legacy;
pub(crate) mod topology;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::app::AdminState;
use crate::directory::LIST_PROPERTIES;
use crate::error::{AppError, AppResult};
use crate::stalwart::{SINGLETON_ID, Stalwart};

const MAX_ENTRIES: usize = 256;
const MAX_ADDRESS_LEN: usize = 254;
const SCRIPT_NAME: &str = "starmin-list-admission";
const ENTRY_PREFIX: &str = "starmin-list-admission-entry-";
const MARKER: &str = "# starmin-list-admission ";
const LIST_LOCK_KEY: i64 = 0x5354_4c49_5354_4144;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    version: u8,
    original_script: Value,
    policies: BTreeMap<String, SenderPolicy>,
}

struct NativeState {
    stage: Value,
    scripts: Vec<Value>,
    lists: Vec<Value>,
    domains: Vec<Value>,
    milters: Vec<Value>,
    hooks: Vec<Value>,
    interpreter: Value,
    authentication: Value,
    metadata: Option<Metadata>,
    revision: String,
}

fn drift() -> AppError {
    AppError::conflict(
        "lists.admission_drift",
        "Native admission configuration has changed; resolve the conflict before editing",
    )
}

fn unsupported() -> AppError {
    AppError::conflict(
        "lists.admission_unsupported",
        "Native recipient configuration cannot be protected safely",
    )
}

fn unknown() -> AppError {
    AppError::conflict(
        "lists.admission_outcome_unknown",
        "The native write or activation may have succeeded; inspect native configuration before retrying",
    )
}

fn require_revision(actual: &str, requested: &str) -> AppResult<()> {
    if actual != requested {
        return Err(AppError::conflict(
            "lists.admission_stale",
            "Admission state changed; reload it before saving",
        ));
    }
    Ok(())
}

fn revision(snapshot: &Value) -> AppResult<String> {
    let bytes = serde_json::to_vec(snapshot).map_err(AppError::internal)?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

fn snapshot_revision(snapshot: &Value) -> AppResult<String> {
    let mut stable = snapshot.clone();
    let domains = stable
        .get_mut("domains")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| AppError::upstream("native domain snapshot is malformed"))?;
    for domain in domains {
        // This server-generated DNS presentation has nondeterministic record order;
        // all persisted domain configuration remains part of the revision.
        domain
            .as_object_mut()
            .ok_or_else(|| AppError::upstream("native domain snapshot is malformed"))?
            .remove("dnsZoneFile");
    }
    revision(&stable)
}

/// Serialize all Starmin list and admission mutations across instances.
pub(crate) async fn lock(state: &AdminState) -> AppResult<sqlx::Transaction<'_, sqlx::Postgres>> {
    lock_pool(&state.db).await
}

async fn lock_pool(db: &sqlx::PgPool) -> AppResult<sqlx::Transaction<'_, sqlx::Postgres>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(LIST_LOCK_KEY)
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Release the transaction before the caller records the operation's audit result.
pub(crate) async fn under_lock<T>(
    lock: sqlx::Transaction<'_, sqlx::Postgres>,
    work: impl std::future::Future<Output = AppResult<T>>,
) -> AppResult<T> {
    let result = work.await;
    lock.rollback().await?;
    result
}

fn query_ids(response: &Value) -> AppResult<&Vec<Value>> {
    let ids = response
        .get("ids")
        .and_then(Value::as_array)
        .ok_or_else(|| AppError::upstream("native query has no ids"))?;
    let total = response
        .get("total")
        .and_then(Value::as_u64)
        .ok_or_else(|| AppError::upstream("native query has no total"))?;
    let unique: BTreeSet<&str> = ids
        .iter()
        .map(|id| {
            id.as_str()
                .ok_or_else(|| AppError::upstream("native query id is invalid"))
        })
        .collect::<AppResult<_>>()?;
    if total != ids.len() as u64 || unique.len() != ids.len() || ids.len() > 20_000 {
        return Err(AppError::upstream(
            "native query is incomplete or exceeds safe bounds",
        ));
    }
    Ok(ids)
}

/// Read a complete native collection, refusing incomplete or malformed replies.
async fn all(stalwart: &Stalwart, object: &str, properties: &[&str]) -> AppResult<Vec<Value>> {
    let response = stalwart
        .manage(
            &format!("x:{object}/query"),
            json!({"filter":{}, "calculateTotal":true}),
        )
        .await?;
    let ids = query_ids(&response)?;
    let mut result = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(250) {
        let args = if properties.is_empty() {
            json!({"ids":chunk})
        } else {
            json!({"ids":chunk,"properties":properties})
        };
        let response = stalwart.manage(&format!("x:{object}/get"), args).await?;
        let list = response
            .get("list")
            .and_then(Value::as_array)
            .ok_or_else(|| AppError::upstream("native get has no list"))?;
        let found: BTreeSet<&str> = list
            .iter()
            .map(|v| {
                v.get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::upstream("native object has no id"))
            })
            .collect::<AppResult<_>>()?;
        let expected: BTreeSet<&str> = chunk.iter().filter_map(Value::as_str).collect();
        if found != expected
            || list.len() != expected.len()
            || response
                .get("notFound")
                .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()))
        {
            return Err(AppError::upstream("native get is incomplete"));
        }
        result.extend(list.iter().cloned());
    }
    result.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Ok(result)
}

fn script_named<'a>(scripts: &'a [Value], name: &str) -> AppResult<Option<&'a Value>> {
    let mut found = None;
    for script in scripts {
        let actual = script
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::upstream("native script has no name"))?;
        if actual.eq_ignore_ascii_case(name) {
            if found.is_some() {
                return Err(drift());
            }
            found = Some(script);
        }
    }
    Ok(found)
}

fn script_contents(script: &Value) -> AppResult<&str> {
    if script.get("isActive").and_then(Value::as_bool) != Some(true) {
        return Err(drift());
    }
    script
        .get("contents")
        .and_then(Value::as_str)
        .ok_or_else(drift)
}

fn target(value: &str) -> AppResult<Option<&str>> {
    if value == "false" {
        return Ok(None);
    }
    let value = value
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .ok_or_else(unsupported)?;
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err(unsupported());
    }
    Ok(Some(value))
}

fn entry_name(name: &str) -> String {
    let digest = Sha256::digest(name.to_ascii_lowercase().as_bytes());
    let encoded = hex::encode(digest);
    format!("{ENTRY_PREFIX}{}", &encoded[..24])
}

fn entry_body(name: &str) -> String {
    format!(
        "require [\"include\"];\ninclude :global \"{SCRIPT_NAME}\";\ninclude :global \"{name}\";"
    )
}

/// Preserve branch conditions and order; only replace literal return values.
fn attachment(original: &Value) -> AppResult<(Value, BTreeMap<String, String>)> {
    let object = original.as_object().ok_or_else(unsupported)?;
    if object.len() != 2 {
        return Err(unsupported());
    }
    let branches = object
        .get("match")
        .and_then(Value::as_object)
        .ok_or_else(unsupported)?;
    let fallback = object
        .get("else")
        .and_then(Value::as_str)
        .ok_or_else(unsupported)?;
    let mut entries = BTreeMap::new();
    let mut replace = |value: &str| -> AppResult<String> {
        if let Some(name) = target(value)? {
            if name.eq_ignore_ascii_case(SCRIPT_NAME)
                || name.to_ascii_lowercase().starts_with(ENTRY_PREFIX)
            {
                return Err(unsupported());
            }
            let entry = entry_name(name);
            if entries
                .insert(entry.clone(), name.to_owned())
                .is_some_and(|old: String| !old.eq_ignore_ascii_case(name))
            {
                return Err(unsupported());
            }
            Ok(format!("'{entry}'"))
        } else {
            Ok(format!("'{SCRIPT_NAME}'"))
        }
    };
    let mut projected = serde_json::Map::new();
    for (key, branch) in branches {
        let index: u32 = key.parse().map_err(|_| unsupported())?;
        if index.to_string() != *key {
            return Err(unsupported());
        }
        let branch = branch.as_object().ok_or_else(unsupported)?;
        if branch.len() != 2 {
            return Err(unsupported());
        }
        let condition = branch
            .get("if")
            .and_then(Value::as_str)
            .ok_or_else(unsupported)?;
        let then = branch
            .get("then")
            .and_then(Value::as_str)
            .ok_or_else(unsupported)?;
        projected.insert(key.clone(), json!({"if":condition, "then":replace(then)?}));
    }
    let fallback = replace(fallback)?;
    Ok((json!({"match":projected,"else":fallback}), entries))
}

fn metadata_from(script: &str) -> AppResult<Metadata> {
    let (line, _) = script.split_once('\n').ok_or_else(drift)?;
    let raw = line.strip_prefix(MARKER).ok_or_else(drift)?;
    let metadata: Metadata = serde_json::from_str(raw).map_err(|_| drift())?;
    if metadata.version != 1 || serde_json::to_string(&metadata).map_err(AppError::internal)? != raw
    {
        return Err(drift());
    }
    Ok(metadata)
}

fn body(
    metadata: &Metadata,
    lists: &[Value],
    domains: &[Value],
) -> AppResult<(String, compiler::Compiled)> {
    let compiled = compiler::compile(lists, domains, &metadata.policies)?;
    let text = format!(
        "{MARKER}{}\n{}",
        serde_json::to_string(metadata).map_err(AppError::internal)?,
        compiled.body
    );
    if text.len() > 128 * 1024 {
        return Err(unsupported());
    }
    Ok((text.trim().to_owned(), compiled))
}

async fn snapshot(state: &AdminState) -> AppResult<NativeState> {
    let rcpt_settings = state
        .stalwart
        .manage_singleton("MtaStageRcpt", &["script", "rewrite"])
        .await?
        .ok_or_else(|| AppError::upstream("native RCPT settings unavailable"))?;
    let scripts = all(
        &state.stalwart,
        "SieveSystemScript",
        &["name", "isActive", "contents"],
    )
    .await?;
    let lists = all(&state.stalwart, "MailingList", LIST_PROPERTIES).await?;
    let domains = all(&state.stalwart, "Domain", &[]).await?;
    let milters = all(&state.stalwart, "MtaMilter", &["enable", "stages"]).await?;
    let hooks = all(&state.stalwart, "MtaHook", &["enable", "stages"]).await?;
    let interpreter = state
        .stalwart
        .manage_singleton(
            "SieveSystemInterpreter",
            &["maxCpuCycles", "maxNestedIncludes", "maxVarSize"],
        )
        .await?
        .ok_or_else(|| AppError::upstream("native Sieve interpreter settings unavailable"))?;
    let authentication = state
        .stalwart
        .manage_singleton("Authentication", &["directoryId"])
        .await?
        .ok_or_else(|| AppError::upstream("native authentication settings unavailable"))?;
    let metadata = match script_named(&scripts, SCRIPT_NAME)? {
        Some(script) => Some(metadata_from(script_contents(script)?)?),
        None => None,
    };
    let revision = snapshot_revision(
        &json!({"stage":rcpt_settings,"scripts":scripts,"lists":lists,"domains":domains,"milters":milters,"hooks":hooks,"interpreter":interpreter,"authentication":authentication}),
    )?;
    Ok(NativeState {
        stage: rcpt_settings,
        scripts,
        lists,
        domains,
        milters,
        hooks,
        interpreter,
        authentication,
        metadata,
        revision,
    })
}

fn safe_native_paths(state: &NativeState, original: &Value) -> AppResult<()> {
    if state
        .authentication
        .get("directoryId")
        .is_none_or(|value| !value.is_null())
    {
        return Err(unsupported());
    }
    if state.interpreter["maxCpuCycles"]
        .as_u64()
        .is_none_or(|n| n < 1_048_576)
        || state.interpreter["maxNestedIncludes"]
            .as_u64()
            .is_none_or(|n| n < 2)
        || state.interpreter["maxVarSize"]
            .as_u64()
            .is_none_or(|n| n < 1024)
    {
        return Err(unsupported());
    }
    if state.stage.get("rewrite") != Some(&json!({"match":{},"else":"false"}))
        || !state.milters.is_empty()
        || !state.hooks.is_empty()
    {
        return Err(unsupported());
    }
    let (_, entries) = attachment(original)?;
    for name in entries.values() {
        let script = script_named(&state.scripts, name)?.ok_or_else(unsupported)?;
        let content = script_contents(script)?;
        // Only a parsed read-only subset can run after the admission checks.
        if !legacy::is_safe(content) {
            return Err(unsupported());
        }
    }
    Ok(())
}

fn verify(state: &NativeState) -> AppResult<Option<compiler::Compiled>> {
    let Some(metadata) = &state.metadata else {
        if state.scripts.iter().any(|s| {
            s["name"]
                .as_str()
                .is_some_and(|name| name.to_ascii_lowercase().starts_with(ENTRY_PREFIX))
        }) {
            return Err(drift());
        }
        if state.stage["script"]
            .to_string()
            .to_ascii_lowercase()
            .contains(SCRIPT_NAME)
        {
            return Err(drift());
        }
        return Ok(None);
    };
    safe_native_paths(state, &metadata.original_script)?;
    let (expected, compiled) = body(metadata, &state.lists, &state.domains)?;
    let script = script_named(&state.scripts, SCRIPT_NAME)?.ok_or_else(drift)?;
    if script_contents(script)? != expected {
        return Err(drift());
    }
    let (attachment_value, entries) = attachment(&metadata.original_script)?;
    if state.stage.get("script") != Some(&attachment_value) {
        return Err(drift());
    }
    for (entry, original) in &entries {
        let script = script_named(&state.scripts, entry)?.ok_or_else(drift)?;
        if script_contents(script)? != entry_body(original) {
            return Err(drift());
        }
    }
    for script in &state.scripts {
        if let Some(name) = script["name"]
            .as_str()
            .filter(|s| s.to_ascii_lowercase().starts_with(ENTRY_PREFIX))
            && !entries.contains_key(name)
        {
            return Err(drift());
        }
    }
    Ok(Some(compiled))
}

fn view(state: &NativeState, id: &str) -> AppResult<ListAdmissionView> {
    if !state
        .lists
        .iter()
        .any(|list| list["id"].as_str() == Some(id))
    {
        return Err(AppError::NotFound("mailing list"));
    }
    let compiled = verify(state)?;
    let policy = state.metadata.as_ref().and_then(|m| m.policies.get(id));
    Ok(ListAdmissionView {
        policy: policy.cloned().unwrap_or_else(|| SenderPolicy::Open {
            allow: vec![],
            deny: vec![],
        }),
        revision: state.revision.clone(),
        configured: policy.is_some(),
        inherited_from: compiled
            .and_then(|c| c.inherited.get(id).cloned())
            .unwrap_or_default(),
        reload_warning_count: None,
    })
}

pub(crate) async fn get(state: &AdminState, id: &str) -> AppResult<ListAdmissionView> {
    // Readers must not mistake a temporary union identical to the old body for
    // a completed topology transition.
    let _lock = lock(state).await?;
    view(&snapshot(state).await?, id)
}

async fn save_script(
    state: &AdminState,
    existing: Option<&Value>,
    name: &str,
    contents: &str,
) -> AppResult<()> {
    let args = if let Some(existing) = existing {
        let id = existing["id"].as_str().ok_or_else(drift)?;
        json!({"update":{id:{"contents":contents,"isActive":true}}})
    } else {
        json!({"create":{"admission":{"name":name,"contents":contents,"isActive":true}}})
    };
    state.stalwart.manage_set("SieveSystemScript", args).await?;
    Ok(())
}

fn reload_warning_count(response: &Value) -> AppResult<u32> {
    use crate::server::operations::{ServerAction, ServerActionRequest};
    let request = ServerActionRequest {
        action: ServerAction::ReloadSettings,
        confirm: true,
    };
    request.project_native(response)?;
    let warnings = response
        .pointer("/created/operation/warnings")
        .and_then(Value::as_object)
        .ok_or_else(unknown)?;
    if warnings.values().any(|value| value.as_bool() != Some(true)) {
        return Err(unknown());
    }
    u32::try_from(warnings.len()).map_err(|_| unknown())
}

async fn reload(state: &AdminState) -> AppResult<u32> {
    use crate::server::operations::{ServerAction, ServerActionRequest};
    let request = ServerActionRequest {
        action: ServerAction::ReloadSettings,
        confirm: true,
    };
    let response = state
        .stalwart
        .manage_bounded("x:Action/set", request.native_arguments()?)
        .await?;
    reload_warning_count(&response)
}

pub(crate) async fn set(
    state: &AdminState,
    id: &str,
    request: SetListAdmission,
) -> AppResult<ListAdmissionView> {
    let lock = lock(state).await?;
    under_lock(lock, async {
        let current = snapshot(state).await?;
        view(&current, id)?;
        require_revision(&current.revision, &request.revision)?;
        if !request.confirm {
            return Err(AppError::invalid(
                "lists.admission_invalid",
                "Explicit confirmation is required",
            ));
        }
        let original = current.metadata.as_ref().map_or_else(
            || current.stage["script"].clone(),
            |m| m.original_script.clone(),
        );
        safe_native_paths(&current, &original)?;
        let (attached, entries) = attachment(&original)?;
        let mut metadata = current.metadata.clone().unwrap_or(Metadata {
            version: 1,
            original_script: original,
            policies: BTreeMap::new(),
        });
        match request.policy {
            SenderPolicy::Open { .. } => {
                metadata.policies.remove(id);
            }
            policy @ SenderPolicy::Authenticated { .. } => {
                metadata.policies.insert(id.to_owned(), policy);
            }
        }
        let (contents, _) = body(&metadata, &current.lists, &current.domains)?;
        let check = snapshot(state).await?;
        require_revision(&check.revision, &current.revision)?;
        for (name, original) in &entries {
            if script_named(&current.scripts, name)?.is_none() {
                save_script(state, None, name, &entry_body(original))
                    .await
                    .map_err(|_| unknown())?;
            }
        }
        save_script(
            state,
            script_named(&current.scripts, SCRIPT_NAME)?,
            SCRIPT_NAME,
            &contents,
        )
        .await
        .map_err(|_| unknown())?;
        if current.stage.get("script") != Some(&attached) {
            state
                .stalwart
                .manage_set(
                    "MtaStageRcpt",
                    json!({"update":{SINGLETON_ID:{"script":attached}}}),
                )
                .await
                .map_err(|_| unknown())?;
        }
        let saved = snapshot(state).await.map_err(|_| unknown())?;
        verify(&saved).map_err(|_| unknown())?;
        if saved
            .metadata
            .as_ref()
            .and_then(|m| serde_json::to_value(m).ok())
            != serde_json::to_value(&metadata).ok()
        {
            return Err(unknown());
        }
        let warning_count = reload(state).await.map_err(|_| unknown())?;
        state.directory.invalidate().await;
        let saved = snapshot(state).await.map_err(|_| unknown())?;
        if saved
            .metadata
            .as_ref()
            .and_then(|m| serde_json::to_value(m).ok())
            != serde_json::to_value(&metadata).ok()
        {
            return Err(unknown());
        }
        let mut result = view(&saved, id).map_err(|_| unknown())?;
        result.reload_warning_count = Some(warning_count);
        Ok(result)
    })
    .await
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub(crate) enum SenderPolicy {
    Open {
        allow: Vec<String>,
        deny: Vec<String>,
    },
    Authenticated {
        allow: Vec<String>,
        deny: Vec<String>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPolicy {
    mode: String,
    allow: Vec<String>,
    deny: Vec<String>,
}

fn normalize_entries<E: de::Error>(entries: Vec<String>) -> Result<Vec<String>, E> {
    if entries.len() > MAX_ENTRIES {
        return Err(E::custom("too many sender entries"));
    }
    let mut result = Vec::with_capacity(entries.len());
    for entry in entries {
        if entry.len() > MAX_ADDRESS_LEN || !entry.is_ascii() {
            return Err(E::custom("invalid sender entry"));
        }
        let entry = entry.to_ascii_lowercase();
        let Some((local, domain)) = entry.split_once('@') else {
            return Err(E::custom("invalid sender entry"));
        };
        let valid_local = local == "*"
            || (!local.is_empty()
                && !local.starts_with('.')
                && !local.ends_with('.')
                && !local.contains("..")
                && local
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'+-/=?^_`{|}~".contains(&b)));
        let valid_domain = domain.len() <= 253
            && domain.contains('.')
            && domain.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            });
        if !valid_local || !valid_domain || local.len() > 64 {
            return Err(E::custom("invalid sender entry"));
        }
        result.push(entry);
    }
    result.sort_unstable();
    result.dedup();
    Ok(result)
}

impl<'de> Deserialize<'de> for SenderPolicy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawPolicy::deserialize(deserializer)?;
        let allow = normalize_entries(raw.allow)?;
        let deny = normalize_entries(raw.deny)?;
        match raw.mode.as_str() {
            "open" if allow.is_empty() && deny.is_empty() => Ok(Self::Open { allow, deny }),
            "authenticated" => Ok(Self::Authenticated { allow, deny }),
            _ => Err(de::Error::custom("invalid sender policy")),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ListAdmissionView {
    pub(crate) policy: SenderPolicy,
    pub(crate) revision: String,
    pub(crate) configured: bool,
    pub(crate) inherited_from: Vec<String>,
    /// Number of native reload warnings, present only after a successful save.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reload_warning_count: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetListAdmission {
    pub(crate) policy: SenderPolicy,
    pub(crate) revision: String,
    pub(crate) confirm: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn audit_acquires_after_list_lock_releases_on_success_and_failure() {
        use crate::auth::{Operator, Role};
        use sqlx::postgres::PgPoolOptions;
        use std::time::Duration;

        let setup = match crate::scratch::pool().await {
            Ok(pool) => pool,
            Err(reason) => return reason.skip("list lock audit ordering"),
        };
        let options = (*setup.connect_options()).clone();
        setup.close().await;
        let db = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options.clone())
            .await
            .unwrap();
        let probe = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        let op = Operator {
            user_id: 0,
            login: "test".into(),
            name: "test".into(),
            role: Role::Admin,
            delegation: None,
            csrf_token: String::new(),
            ip: None,
        };
        let target = crate::scratch::scope("list-lock-audit");
        for (failure, expected_outcome) in [(false, "ok"), (true, "error")] {
            let lock = lock_pool(&db).await.unwrap();
            let work = under_lock(lock, async {
                let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
                    .bind(LIST_LOCK_KEY)
                    .fetch_one(&probe)
                    .await
                    .unwrap();
                assert!(!acquired, "the lock must cover native work");
                if failure {
                    Err(AppError::upstream("simulated native failure"))
                } else {
                    Ok(())
                }
            });
            let result = tokio::time::timeout(
                Duration::from_secs(5),
                crate::audit::run(
                    &db,
                    &op,
                    "list.lock.test",
                    &target,
                    json!({"failure":failure}),
                    work,
                ),
            )
            .await
            .expect("audit must acquire the single connection after lock release");
            assert_eq!(result.is_err(), failure);
            let outcome: String = sqlx::query_scalar("SELECT outcome FROM audit_log WHERE action = $1 AND target = $2 ORDER BY id DESC LIMIT 1")
                .bind("list.lock.test").bind(&target).fetch_one(&db).await.unwrap();
            assert_eq!(outcome, expected_outcome);
            let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
                .bind(LIST_LOCK_KEY)
                .fetch_one(&probe)
                .await
                .unwrap();
            assert!(acquired, "the lock must be released after work");
        }
        probe.close().await;
        db.close().await;
    }

    #[test]
    fn reload_accepts_acknowledged_native_warning_maps() {
        assert_eq!(
            reload_warning_count(&json!({"created":{"operation":{"id":"b","warnings":{}}}}))
                .unwrap(),
            0
        );
        assert_eq!(
            reload_warning_count(
                &json!({"created":{"operation":{"id":"b","warnings":{"first":true,"second":true}}}})
            )
            .unwrap(),
            2
        );
    }

    #[test]
    fn reload_rejects_malformed_maps_or_unacknowledged_operations() {
        for response in [
            json!({"created":{"operation":{"id":"b"}}}),
            json!({"created":{"operation":{"id":"b","warnings":[]}}}),
            json!({"created":{"operation":{"id":"b","warnings":{"bad":false}}}}),
            json!({"created":{"operation":{"id":"b","warnings":{"bad":"true"}}}}),
            json!({"created":{"operation":{"warnings":{}}}}),
            json!({"created":{"operation":{"id":"b","warnings":{}}},"notCreated":{"operation":{"type":"error"}}}),
            json!({"notCreated":{"operation":{"type":"error"}}}),
        ] {
            assert!(reload_warning_count(&response).is_err());
        }
    }

    #[test]
    fn warning_count_is_only_serialized_when_available() {
        let mut result = ListAdmissionView {
            policy: SenderPolicy::Open {
                allow: vec![],
                deny: vec![],
            },
            revision: "revision".into(),
            configured: false,
            inherited_from: vec![],
            reload_warning_count: None,
        };
        assert!(
            serde_json::to_value(&result)
                .unwrap()
                .get("reload_warning_count")
                .is_none()
        );
        result.reload_warning_count = Some(2);
        assert_eq!(
            serde_json::to_value(&result).unwrap()["reload_warning_count"],
            2
        );
    }

    #[test]
    fn revision_ignores_derived_dns_zone_but_tracks_domain_configuration() {
        let first = json!({"domains":[{"id":"d","name":"example.com","aliases":{},"subAddressing":{"@type":"Enabled"},"catchAllAddress":null,"dnsZoneFile":"record-a\nrecord-b"}],"stage":{"script":{"match":{},"else":"false"}},"lists":[{"id":"l","recipients":{}}],"scripts":[{"name":"routing","contents":"stop;"}]});
        let mut second = first.clone();
        second["domains"][0]["dnsZoneFile"] = json!("record-b\nrecord-a");
        assert_eq!(
            snapshot_revision(&first).unwrap(),
            snapshot_revision(&second).unwrap()
        );
        second["domains"][0]["catchAllAddress"] = json!("list@example.com");
        assert_ne!(
            snapshot_revision(&first).unwrap(),
            snapshot_revision(&second).unwrap()
        );
        second = first.clone();
        second["domains"][0]["aliases"] = json!({"example.org":true});
        assert_ne!(
            snapshot_revision(&first).unwrap(),
            snapshot_revision(&second).unwrap()
        );
        second = first.clone();
        second["domains"][0]["subAddressing"] = json!({"@type":"Disabled"});
        assert_ne!(
            snapshot_revision(&first).unwrap(),
            snapshot_revision(&second).unwrap()
        );
        second = first.clone();
        second["stage"]["script"]["else"] = json!("'foreign'");
        assert_ne!(
            snapshot_revision(&first).unwrap(),
            snapshot_revision(&second).unwrap()
        );
        second = first.clone();
        second["lists"][0]["recipients"]["user@example.com"] = json!(true);
        let changed = snapshot_revision(&second).unwrap();
        assert_eq!(
            require_revision(&changed, &snapshot_revision(&first).unwrap())
                .unwrap_err()
                .code(),
            "lists.admission_stale"
        );
        second = first.clone();
        second["scripts"][0]["contents"] = json!("reject \"no\";");
        assert_ne!(
            snapshot_revision(&first).unwrap(),
            snapshot_revision(&second).unwrap()
        );
        assert!(snapshot_revision(&json!({"domains":[null]})).is_err());
    }

    #[test]
    fn attachment_accepts_native_expression_maps() {
        let original = json!({"match":{"2":{"if":"true","then":"'legacy'"},"10":{"if":"false","then":"false"}},"else":"false"});
        let (actual, entries) = attachment(&original).unwrap();
        assert_eq!(actual["match"]["2"]["if"], "true");
        assert_eq!(actual["match"]["10"]["if"], "false");
        assert_eq!(entries.len(), 1);
        assert!(attachment(&json!({"match":[],"else":"false"})).is_err());
    }

    #[test]
    fn generated_scripts_match_native_trim() {
        let metadata = Metadata {
            version: 1,
            original_script: json!({"match":{},"else":"false"}),
            policies: BTreeMap::new(),
        };
        let (main, _) = body(&metadata, &[], &[]).unwrap();
        assert_eq!(main, main.trim());
        let wrapper = entry_body("routing");
        assert_eq!(wrapper, wrapper.trim());
        assert!(metadata_from(&main).is_ok());
    }

    #[test]
    fn safe_legacy_changes_advance_revision_but_mutations_are_refused() {
        let first = "require [\"envelope\", \"reject\"]; if envelope :is \"to\" \"a@example.com\" { reject \"one\"; }";
        let second = first.replace("one", "two");
        let original = json!({"match":{},"else":"'routing'"});
        let metadata = Metadata {
            version: 1,
            original_script: original.clone(),
            policies: BTreeMap::new(),
        };
        let (main, _) = body(&metadata, &[], &[]).unwrap();
        let (attached, entries) = attachment(&original).unwrap();
        let entry = entries.keys().next().unwrap();
        let mut state = NativeState {
            stage: json!({"script":attached,"rewrite":{"match":{},"else":"false"}}),
            scripts: vec![
                json!({"name":"routing","isActive":true,"contents":first}),
                json!({"name":SCRIPT_NAME,"isActive":true,"contents":main}),
                json!({"name":entry,"isActive":true,"contents":entry_body("routing")}),
            ],
            lists: vec![],
            domains: vec![],
            milters: vec![],
            hooks: vec![],
            interpreter: json!({"maxCpuCycles":1_048_576,"maxNestedIncludes":5,"maxVarSize":52_428_800}),
            authentication: json!({"directoryId":null}),
            metadata: Some(metadata),
            revision: String::new(),
        };
        assert!(verify(&state).is_ok());
        state.scripts[0]["contents"] = json!(second);
        assert!(verify(&state).is_ok());
        assert_ne!(
            revision(&json!({"scripts":[{"contents":first}]})).unwrap(),
            revision(&json!({"scripts":[{"contents":second}]})).unwrap()
        );
        state.scripts[0]["contents"] = json!("set \"envelope.to\" \"b@example.com\";");
        assert!(verify(&state).is_err());
    }

    #[test]
    fn policy_normalizes_and_deduplicates() {
        let policy: SenderPolicy = serde_json::from_value(json!({"mode":"authenticated", "allow":["User@Example.COM", "user@example.com", "*@EXAMPLE.ORG"], "deny":[]})).unwrap();
        assert_eq!(
            serde_json::to_value(policy).unwrap(),
            json!({"mode":"authenticated", "allow":["*@example.org", "user@example.com"], "deny":[]})
        );
    }

    #[test]
    fn policy_rejects_malformed_or_unknown_input() {
        for entry in [
            "x*@example.com",
            "a@-example.com",
            "a@example..com",
            "a\n@example.com",
            "é@example.com",
            "a@example.com\\\"",
        ] {
            assert!(
                serde_json::from_value::<SenderPolicy>(
                    json!({"mode":"authenticated", "allow":[entry], "deny":[]})
                )
                .is_err(),
                "{entry:?}"
            );
        }
        for policy in [
            json!({"mode":"open", "allow":["a@example.com"], "deny":[]}),
            json!({"mode":"authenticated", "allow":[], "deny":[], "extra":true}),
            json!({"mode":"authenticated", "allow":vec!["a@example.com"; MAX_ENTRIES + 1], "deny":[]}),
        ] {
            assert!(serde_json::from_value::<SenderPolicy>(policy).is_err());
        }
    }

    #[test]
    fn attachment_preserves_conditions_and_rejects_dynamic_targets() {
        let original = json!({"match":{"0":{"if":"authenticated_as == 'a@example.org'","then":"'legacy'"}},"else":"false"});
        let (attached, entries) = attachment(&original).unwrap();
        assert_eq!(attached["match"]["0"]["if"], original["match"]["0"]["if"]);
        assert_eq!(attached["else"], format!("'{SCRIPT_NAME}'"));
        assert_eq!(entries.len(), 1);
        assert!(attachment(&json!({"match":{},"else":"recipient"})).is_err());
        assert!(
            attachment(&json!({"match":{"01":{"if":"true","then":"false"}},"else":"false"}))
                .is_err()
        );
    }

    #[test]
    fn rejects_malformed_metadata() {
        assert!(metadata_from("# starmin-list-admission {}\n").is_err());
        assert!(metadata_from("# foreign {}\n").is_err());
        assert!(metadata_from("# starmin-list-admission {\"version\":1,\"original_script\":{},\"policies\":{},\"extra\":true}\n").is_err());
    }

    #[test]
    fn revision_rejects_stale_writes() {
        assert!(require_revision("current", "current").is_ok());
        assert_eq!(
            require_revision("current", "stale").unwrap_err().code(),
            "lists.admission_stale"
        );
    }

    #[test]
    fn malformed_or_incomplete_native_queries_are_rejected() {
        for value in [
            json!({}),
            json!({"ids":[],"total":1}),
            json!({"ids":["a","a"],"total":2}),
            json!({"ids":[42],"total":1}),
        ] {
            assert!(query_ids(&value).is_err());
        }
        assert!(query_ids(&json!({"ids":["a"],"total":1})).is_ok());
    }
}
