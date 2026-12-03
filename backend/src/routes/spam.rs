//! Global anti-spam configuration of the server.
//!
//! Everything here is Stalwart's native registry: reads are `<object>/get`, changes are
//! `<object>/set`. The panel stores no configuration copy. Reads require `ViewSpam`;
//! changes require `ManageSpam`, pass through [`audit::run`], and confirm native readback.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch};
use serde::Serialize;
use serde_json::{Value, json};
use utoipa::{OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, Operator};
use crate::directory::load_all;
use crate::error::{AppError, AppResult};
use crate::spam::{
    DnsblServer, DnsblServerCreate, DnsblServerPatch, DnsblSettings, DnsblSettingsPatch,
    FileExtension, FileExtensionCreate, FileExtensionPatch, FtrlParameters, LlmView, ModelSize,
    SETTINGS_PROPERTIES, SpamClassifier, SpamClassifierModel, SpamClassifierPatch, SpamExpression,
    SpamExpressionBranch, SpamPyzor, SpamPyzorPatch, SpamRule, SpamRuleCreate, SpamRuleKind,
    SpamRulePatch, SpamSettings, SpamTag, SpamTagCreate, SpamTagKind, SpamTagPatch,
};
use crate::stalwart::{SINGLETON_ID, Stalwart};

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/spam/settings", get(spam_settings).put(save_spam_settings))
        .route("/spam/rules", get(spam_rules).post(create_spam_rule))
        .route(
            "/spam/rules/{id}",
            patch(patch_spam_rule).delete(delete_spam_rule),
        )
        .route("/spam/tags", get(spam_tags).post(create_spam_tag))
        .route(
            "/spam/tags/{id}",
            patch(patch_spam_tag).delete(delete_spam_tag),
        )
        .route("/spam/dnsbl", get(spam_dnsbl))
        .route(
            "/spam/dnsbl/servers",
            axum::routing::post(create_dnsbl_server),
        )
        .route(
            "/spam/dnsbl/servers/{id}",
            patch(patch_dnsbl_server).delete(delete_dnsbl_server),
        )
        .route("/spam/dnsbl/settings", patch(patch_dnsbl_settings))
        .route(
            "/spam/file-extensions",
            get(spam_file_extensions).post(create_file_extension),
        )
        .route(
            "/spam/file-extensions/{id}",
            patch(patch_file_extension).delete(delete_file_extension),
        )
        .route(
            "/spam/classifier",
            get(spam_classifier).patch(patch_spam_classifier),
        )
        .route("/spam/pyzor", get(spam_pyzor).patch(patch_spam_pyzor))
        .route("/spam/llm", get(spam_llm))
}

#[derive(OpenApi)]
#[openapi(
    paths(
        spam_settings,
        save_spam_settings,
        spam_rules,
        patch_spam_rule,
        spam_tags,
        spam_dnsbl,
        spam_file_extensions,
        spam_classifier,
        spam_pyzor,
        spam_llm,
        create_spam_rule,
        delete_spam_rule,
        create_spam_tag,
        patch_spam_tag,
        delete_spam_tag,
        create_dnsbl_server,
        patch_dnsbl_server,
        delete_dnsbl_server,
        patch_dnsbl_settings,
        create_file_extension,
        patch_file_extension,
        delete_file_extension,
        patch_spam_classifier,
        patch_spam_pyzor,
    ),
    components(schemas(
        SpamSettings,
        SpamSettingsView,
        SpamRule,
        SpamRulePatch,
        SpamExpression,
        SpamExpressionBranch,
        SpamTag,
        DnsblSettings,
        DnsblServer,
        DnsblView,
        FileExtension,
        SpamClassifier,
        ClassifierView,
        SpamPyzor,
        PyzorView,
        LlmView,
        SpamRuleCreate,
        SpamRuleKind,
        SpamTagCreate,
        SpamTagPatch,
        SpamTagKind,
        DnsblServerCreate,
        DnsblServerPatch,
        DnsblSettingsPatch,
        FileExtensionCreate,
        FileExtensionPatch,
        SpamClassifierPatch,
        SpamClassifierModel,
        FtrlParameters,
        ModelSize,
        SpamPyzorPatch,
    ))
)]
pub(crate) struct Api;

const RULE_PROPERTIES: &[&str] = &[
    "@type",
    "name",
    "description",
    "condition",
    "enable",
    "priority",
];
const TAG_PROPERTIES: &[&str] = &["@type", "tag", "score"];
const DNSBL_PROPERTIES: &[&str] = &["@type", "name", "description", "zone", "tag", "enable"];
const DNSBL_SETTINGS_PROPERTIES: &[&str] = &["ipLimit", "domainLimit", "emailLimit", "urlLimit"];
const FILE_EXTENSION_PROPERTIES: &[&str] =
    &["extension", "contentTypes", "isBad", "isArchive", "isNz"];
const CLASSIFIER_PROPERTIES: &[&str] = &[
    "model",
    "holdSamplesFor",
    "trainInterval",
    "reservoirCapacity",
    "minHamSamples",
    "minSpamSamples",
    "learnHamFromCard",
    "learnHamFromReply",
    "learnSpamFromTraps",
    "learnSpamFromRblHits",
];
const PYZOR_PROPERTIES: &[&str] = &[
    "enable",
    "host",
    "port",
    "timeout",
    "ratio",
    "allowCount",
    "blockCount",
];

fn ensure_read(op: &Operator) -> AppResult<()> {
    op.require(Capability::ViewSpam)
}

fn ensure_write(op: &Operator) -> AppResult<()> {
    op.require(Capability::ManageSpam)
}

/// The global settings plus the server's documented defaults for a first save.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct SpamSettingsView {
    /// The server holds explicit `x:SpamSettings` overrides.
    pub(crate) configured: bool,
    /// The live values; `None` when the server has no explicit configuration.
    pub(crate) settings: Option<SpamSettings>,
    /// Stalwart's documented defaults, offered only as a starting point.
    pub(crate) native_defaults: SpamSettings,
}

async fn read_settings(state: &AdminState) -> AppResult<SpamSettingsView> {
    let value = state
        .stalwart
        .manage_singleton("SpamSettings", SETTINGS_PROPERTIES)
        .await?;
    let settings = value.as_ref().map(SpamSettings::from_native).transpose()?;
    Ok(SpamSettingsView {
        configured: settings.is_some(),
        settings,
        native_defaults: SpamSettings::native_defaults(),
    })
}

/// Global anti-spam thresholds and toggles (`x:SpamSettings`).
#[utoipa::path(get, path = "/api/v1/spam/settings", tag = "spam",
    responses((status = 200, body = SpamSettingsView), (status = 403), (status = 502)))]
pub(crate) async fn spam_settings(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<SpamSettingsView>> {
    ensure_read(&op)?;
    Ok(Json(read_settings(&state).await?))
}

/// Change the global anti-spam settings; returns the state read back from Stalwart.
#[utoipa::path(put, path = "/api/v1/spam/settings", tag = "spam",
    request_body = SpamSettings,
    responses((status = 200, body = SpamSettingsView), (status = 400), (status = 403), (status = 502)))]
pub(crate) async fn save_spam_settings(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Json(settings): Json<SpamSettings>,
) -> AppResult<Json<SpamSettingsView>> {
    ensure_write(&op)?;
    settings.validate()?;
    let details = serde_json::to_value(&settings).map_err(AppError::internal)?;
    audit::run(
        &state.db,
        &op,
        "spam.settings.update",
        "global",
        details,
        async {
            let value = native_update(
                &state.stalwart,
                SpamObject::Settings,
                SINGLETON_ID,
                settings.to_native_update(),
            )
            .await?;
            Ok(Json(SpamSettingsView {
                configured: true,
                settings: Some(SpamSettings::from_native(&value)?),
                native_defaults: SpamSettings::native_defaults(),
            }))
        },
    )
    .await
}

/// Native filter rules (`x:SpamRule`).
#[utoipa::path(get, path = "/api/v1/spam/rules", tag = "spam",
    responses((status = 200, body = [SpamRule]), (status = 403), (status = 502)))]
pub(crate) async fn spam_rules(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<Vec<SpamRule>>> {
    ensure_read(&op)?;
    Ok(Json(project(
        &load_all(&state.stalwart, "SpamRule", RULE_PROPERTIES).await?,
        SpamRule::from_native,
    )?))
}

/// Patch rule metadata or its ordered condition, then return fresh native per-ID readback.
#[utoipa::path(patch, path = "/api/v1/spam/rules/{id}", tag = "spam",
    params(("id" = String, Path, description = "Native rule identifier")),
    request_body = SpamRulePatch,
    responses((status = 200, body = SpamRule), (status = 400), (status = 403), (status = 502)))]
pub(crate) async fn patch_spam_rule(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    body: Result<Json<SpamRulePatch>, axum::extract::rejection::JsonRejection>,
) -> AppResult<Json<SpamRule>> {
    ensure_write(&op)?;
    let Json(patch) = body.map_err(|_| {
        AppError::invalid(
            "spam.patch_invalid",
            "submit only typed editable rule properties; only description accepts null",
        )
    })?;
    let update = patch.to_native_update()?;
    audit::run(
        &state.db,
        &op,
        "spam.rule.update",
        &id,
        update.clone(),
        async { update_rule(&state.stalwart, &id, update).await.map(Json) },
    )
    .await
}

async fn update_rule(stalwart: &Stalwart, id: &str, update: Value) -> AppResult<SpamRule> {
    let value = native_update(stalwart, SpamObject::Rule, id, update).await?;
    if value["priority"].as_i64().is_none()
        || value["@type"].as_str().is_none()
        || value.get("description").is_none()
        || !(value["description"].is_null() || value["description"].is_string())
    {
        return Err(AppError::upstream(
            "Native rule readback has malformed metadata",
        ));
    }
    SpamRule::from_native(&value)
}

/// Native score and action tags (`x:SpamTag`).
#[utoipa::path(get, path = "/api/v1/spam/tags", tag = "spam",
    responses((status = 200, body = [SpamTag]), (status = 403), (status = 502)))]
pub(crate) async fn spam_tags(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<Vec<SpamTag>>> {
    ensure_read(&op)?;
    Ok(Json(project(
        &load_all(&state.stalwart, "SpamTag", TAG_PROPERTIES).await?,
        SpamTag::from_native,
    )?))
}

/// DNSBL query limits and the list of DNSBL servers.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct DnsblView {
    /// The server holds explicit `x:SpamDnsblSettings`; `settings` is then `Some`.
    pub(crate) configured: bool,
    pub(crate) settings: Option<DnsblSettings>,
    pub(crate) servers: Vec<DnsblServer>,
    pub(crate) native_defaults: DnsblSettings,
}

#[utoipa::path(get, path = "/api/v1/spam/dnsbl", tag = "spam",
    responses((status = 200, body = DnsblView), (status = 403), (status = 502)))]
pub(crate) async fn spam_dnsbl(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<DnsblView>> {
    ensure_read(&op)?;
    let native = state
        .stalwart
        .manage_singleton("SpamDnsblSettings", DNSBL_SETTINGS_PROPERTIES)
        .await?;
    let settings = native
        .as_ref()
        .map(DnsblSettings::from_native)
        .transpose()?;
    let servers = project(
        &load_all(&state.stalwart, "SpamDnsblServer", DNSBL_PROPERTIES).await?,
        DnsblServer::from_native,
    )?;
    Ok(Json(DnsblView {
        configured: settings.is_some(),
        settings,
        servers,
        native_defaults: DnsblSettings::native_defaults(),
    }))
}

/// Native file-extension classification (`x:SpamFileExtension`).
#[utoipa::path(get, path = "/api/v1/spam/file-extensions", tag = "spam",
    responses((status = 200, body = [FileExtension]), (status = 403), (status = 502)))]
pub(crate) async fn spam_file_extensions(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<Vec<FileExtension>>> {
    ensure_read(&op)?;
    Ok(Json(project(
        &load_all(
            &state.stalwart,
            "SpamFileExtension",
            FILE_EXTENSION_PROPERTIES,
        )
        .await?,
        FileExtension::from_native,
    )?))
}

/// Native classifier training settings (`x:SpamClassifier`).
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ClassifierView {
    pub(crate) configured: bool,
    pub(crate) settings: Option<SpamClassifier>,
    pub(crate) native_defaults: SpamClassifier,
}

#[utoipa::path(get, path = "/api/v1/spam/classifier", tag = "spam",
    responses((status = 200, body = ClassifierView), (status = 403), (status = 502)))]
pub(crate) async fn spam_classifier(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<ClassifierView>> {
    ensure_read(&op)?;
    let value = state
        .stalwart
        .manage_singleton("SpamClassifier", CLASSIFIER_PROPERTIES)
        .await?;
    let settings = value
        .as_ref()
        .map(SpamClassifier::from_native)
        .transpose()?;
    Ok(Json(ClassifierView {
        configured: settings.is_some(),
        settings,
        native_defaults: SpamClassifier::native_defaults(),
    }))
}

/// Native Pyzor settings (`x:SpamPyzor`).
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct PyzorView {
    pub(crate) configured: bool,
    pub(crate) settings: Option<SpamPyzor>,
    pub(crate) native_defaults: SpamPyzor,
}

#[utoipa::path(get, path = "/api/v1/spam/pyzor", tag = "spam",
    responses((status = 200, body = PyzorView), (status = 403), (status = 502)))]
pub(crate) async fn spam_pyzor(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<PyzorView>> {
    ensure_read(&op)?;
    let value = state
        .stalwart
        .manage_singleton("SpamPyzor", PYZOR_PROPERTIES)
        .await?;
    let settings = value.as_ref().map(SpamPyzor::from_native).transpose()?;
    Ok(Json(PyzorView {
        configured: settings.is_some(),
        settings,
        native_defaults: SpamPyzor::native_defaults(),
    }))
}

/// LLM classifier identity, without its credential.
#[utoipa::path(get, path = "/api/v1/spam/llm", tag = "spam",
    responses((status = 200, body = LlmView), (status = 403), (status = 501)))]
pub(crate) async fn spam_llm(
    State(_state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<LlmView>> {
    ensure_read(&op)?;
    Err(AppError::Unsupported {
        code: "spam.llm_unsupported",
        message: "Native SpamAi model tiers cannot be represented by the single-model view".into(),
    })
}

fn project<T>(objects: &[Value], from_native: fn(&Value) -> AppResult<T>) -> AppResult<Vec<T>> {
    objects.iter().map(from_native).collect()
}

type TypedBody<T> = Result<Json<T>, axum::extract::rejection::JsonRejection>;

fn typed<T>(body: TypedBody<T>) -> AppResult<T> {
    body.map(|Json(value)| value).map_err(|_| {
        AppError::invalid(
            "spam.patch_invalid",
            "submit only typed editable properties with their documented nullability",
        )
    })
}

/// Closed native spam registry domain; callers cannot select arbitrary native methods.
#[derive(Clone, Copy)]
enum SpamObject {
    Settings,
    Rule,
    Tag,
    DnsblServer,
    Extension,
    DnsblSettings,
    Classifier,
    Pyzor,
}

impl SpamObject {
    fn name(self) -> &'static str {
        match self {
            Self::Settings => "SpamSettings",
            Self::Rule => "SpamRule",
            Self::Tag => "SpamTag",
            Self::DnsblServer => "SpamDnsblServer",
            Self::Extension => "SpamFileExtension",
            Self::DnsblSettings => "SpamDnsblSettings",
            Self::Classifier => "SpamClassifier",
            Self::Pyzor => "SpamPyzor",
        }
    }

    fn properties(self) -> &'static [&'static str] {
        match self {
            Self::Settings => SETTINGS_PROPERTIES,
            Self::Rule => RULE_PROPERTIES,
            Self::Tag => TAG_PROPERTIES,
            Self::DnsblServer => DNSBL_PROPERTIES,
            Self::Extension => FILE_EXTENSION_PROPERTIES,
            Self::DnsblSettings => DNSBL_SETTINGS_PROPERTIES,
            Self::Classifier => CLASSIFIER_PROPERTIES,
            Self::Pyzor => PYZOR_PROPERTIES,
        }
    }
}

async fn native_read(
    stalwart: &Stalwart,
    object: SpamObject,
    id: &str,
) -> AppResult<Option<Value>> {
    let result = stalwart
        .manage(
            &format!("x:{}/get", object.name()),
            json!({"ids": [id], "properties": object.properties()}),
        )
        .await?;
    let list = result["list"]
        .as_array()
        .ok_or_else(|| AppError::upstream("Native spam readback has no list"))?;
    match list.as_slice() {
        [value] if value["id"].as_str() == Some(id) => Ok(Some(value.clone())),
        [] if result["notFound"]
            .as_array()
            .is_some_and(|ids| ids.contains(&json!(id))) =>
        {
            Ok(None)
        }
        // Unconfigured native singletons return an empty list without a notFound entry.
        [] if id == SINGLETON_ID => Ok(None),
        _ => Err(AppError::upstream(
            "Native spam readback did not identify the requested object",
        )),
    }
}

fn confirms(value: &Value, submitted: &Value) -> bool {
    submitted.as_object().is_some_and(|fields| {
        fields.iter().all(|(key, expected)| {
            value
                .get(key)
                .is_some_and(|actual| native_equal(actual, expected))
        })
    })
}

fn native_equal(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Number(actual), Value::Number(expected)) => {
            actual == expected
                || ((actual.is_f64() || expected.is_f64()) && actual.as_f64() == expected.as_f64())
        }
        (Value::Object(actual), Value::Object(expected)) => {
            actual.len() == expected.len()
                && expected.iter().all(|(key, value)| {
                    actual
                        .get(key)
                        .is_some_and(|actual| native_equal(actual, value))
                })
        }
        _ => actual == expected,
    }
}

async fn native_update(
    stalwart: &Stalwart,
    object: SpamObject,
    id: &str,
    update: Value,
) -> AppResult<Value> {
    // Registry/get in 0.16.24 returns state: None and registry/set does not check
    // ifInState. Dirty patches preserve omitted fields; no false concurrency guarantee.
    // manage_set owns exact native method/ID correlation and acknowledgements.
    stalwart
        .manage_set(object.name(), json!({"update": {id: update}}))
        .await?;
    let fresh = native_read(stalwart, object, id)
        .await?
        .ok_or_else(|| AppError::upstream("Native spam object disappeared after update"))?;
    if !confirms(&fresh, &update) {
        return Err(AppError::upstream(
            "Native spam readback does not confirm submitted properties",
        ));
    }
    Ok(fresh)
}

async fn native_create(stalwart: &Stalwart, object: SpamObject, create: Value) -> AppResult<Value> {
    let result = stalwart
        .manage_set(object.name(), json!({"create": {"spam": create}}))
        .await?;
    let id = result["created"]["spam"]["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| AppError::upstream("Native spam creation was not acknowledged"))?;
    let fresh = native_read(stalwart, object, id)
        .await?
        .ok_or_else(|| AppError::upstream("Native created spam object was not found"))?;
    if !confirms(&fresh, &create) {
        return Err(AppError::upstream(
            "Native spam creation readback does not confirm submitted properties",
        ));
    }
    Ok(fresh)
}

async fn native_delete(stalwart: &Stalwart, object: SpamObject, id: &str) -> AppResult<StatusCode> {
    stalwart
        .manage_set(object.name(), json!({"destroy": [id]}))
        .await?;
    if native_read(stalwart, object, id).await?.is_some() {
        return Err(AppError::upstream(
            "Native spam deletion readback still contains the object",
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/api/v1/spam/rules", tag = "spam", request_body = SpamRuleCreate,
    responses((status = 200, body = SpamRule), (status = 400), (status = 403), (status = 502)))]
async fn create_spam_rule(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: TypedBody<SpamRuleCreate>,
) -> AppResult<Json<SpamRule>> {
    ensure_write(&op)?;
    let create = typed(body)?.to_native()?;
    audit::run(
        &state.db,
        &op,
        "spam.rule.create",
        "new",
        create.clone(),
        async {
            SpamRule::from_native(&native_create(&state.stalwart, SpamObject::Rule, create).await?)
                .map(Json)
        },
    )
    .await
}

#[utoipa::path(delete, path = "/api/v1/spam/rules/{id}", tag = "spam", params(("id" = String, Path)),
    responses((status = 204), (status = 403), (status = 502)))]
async fn delete_spam_rule(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    ensure_write(&op)?;
    audit::run(
        &state.db,
        &op,
        "spam.rule.delete",
        &id,
        json!({}),
        native_delete(&state.stalwart, SpamObject::Rule, &id),
    )
    .await
}

#[utoipa::path(post, path = "/api/v1/spam/tags", tag = "spam", request_body = SpamTagCreate,
    responses((status = 200, body = SpamTag), (status = 400), (status = 403), (status = 502)))]
async fn create_spam_tag(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: TypedBody<SpamTagCreate>,
) -> AppResult<Json<SpamTag>> {
    ensure_write(&op)?;
    let create = typed(body)?.to_native()?;
    audit::run(
        &state.db,
        &op,
        "spam.tag.create",
        "new",
        create.clone(),
        async {
            SpamTag::from_native(&native_create(&state.stalwart, SpamObject::Tag, create).await?)
                .map(Json)
        },
    )
    .await
}

#[utoipa::path(patch, path = "/api/v1/spam/tags/{id}", tag = "spam", params(("id" = String, Path)), request_body = SpamTagPatch,
    responses((status = 200, body = SpamTag), (status = 400), (status = 403), (status = 502)))]
async fn patch_spam_tag(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    body: TypedBody<SpamTagPatch>,
) -> AppResult<Json<SpamTag>> {
    ensure_write(&op)?;
    let patch = typed(body)?;
    audit::run(&state.db, &op, "spam.tag.update", &id, json!({}), async {
        let current = native_read(&state.stalwart, SpamObject::Tag, &id)
            .await?
            .ok_or_else(|| AppError::upstream("Native tag does not exist"))?;
        let update = patch.to_native_update(&current)?;
        SpamTag::from_native(&native_update(&state.stalwart, SpamObject::Tag, &id, update).await?)
            .map(Json)
    })
    .await
}

#[utoipa::path(delete, path = "/api/v1/spam/tags/{id}", tag = "spam", params(("id" = String, Path)),
    responses((status = 204), (status = 403), (status = 502)))]
async fn delete_spam_tag(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    ensure_write(&op)?;
    audit::run(
        &state.db,
        &op,
        "spam.tag.delete",
        &id,
        json!({}),
        native_delete(&state.stalwart, SpamObject::Tag, &id),
    )
    .await
}

#[utoipa::path(post, path = "/api/v1/spam/dnsbl/servers", tag = "spam", request_body = DnsblServerCreate,
    responses((status = 200, body = DnsblServer), (status = 400), (status = 403), (status = 502)))]
async fn create_dnsbl_server(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: TypedBody<DnsblServerCreate>,
) -> AppResult<Json<DnsblServer>> {
    ensure_write(&op)?;
    let create = typed(body)?.to_native()?;
    audit::run(
        &state.db,
        &op,
        "spam.dnsbl-server.create",
        "new",
        create.clone(),
        async {
            DnsblServer::from_native(
                &native_create(&state.stalwart, SpamObject::DnsblServer, create).await?,
            )
            .map(Json)
        },
    )
    .await
}

#[utoipa::path(patch, path = "/api/v1/spam/dnsbl/servers/{id}", tag = "spam", params(("id" = String, Path)), request_body = DnsblServerPatch,
    responses((status = 200, body = DnsblServer), (status = 400), (status = 403), (status = 502)))]
async fn patch_dnsbl_server(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    body: TypedBody<DnsblServerPatch>,
) -> AppResult<Json<DnsblServer>> {
    ensure_write(&op)?;
    let update = typed(body)?.to_native_update()?;
    audit::run(
        &state.db,
        &op,
        "spam.dnsbl-server.update",
        &id,
        update.clone(),
        async {
            DnsblServer::from_native(
                &native_update(&state.stalwart, SpamObject::DnsblServer, &id, update).await?,
            )
            .map(Json)
        },
    )
    .await
}

#[utoipa::path(delete, path = "/api/v1/spam/dnsbl/servers/{id}", tag = "spam", params(("id" = String, Path)),
    responses((status = 204), (status = 403), (status = 502)))]
async fn delete_dnsbl_server(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    ensure_write(&op)?;
    audit::run(
        &state.db,
        &op,
        "spam.dnsbl-server.delete",
        &id,
        json!({}),
        native_delete(&state.stalwart, SpamObject::DnsblServer, &id),
    )
    .await
}

#[utoipa::path(post, path = "/api/v1/spam/file-extensions", tag = "spam", request_body = FileExtensionCreate,
    responses((status = 200, body = FileExtension), (status = 400), (status = 403), (status = 502)))]
async fn create_file_extension(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: TypedBody<FileExtensionCreate>,
) -> AppResult<Json<FileExtension>> {
    ensure_write(&op)?;
    let create = typed(body)?.to_native()?;
    audit::run(
        &state.db,
        &op,
        "spam.file-extension.create",
        "new",
        create.clone(),
        async {
            FileExtension::from_native(
                &native_create(&state.stalwart, SpamObject::Extension, create).await?,
            )
            .map(Json)
        },
    )
    .await
}

#[utoipa::path(patch, path = "/api/v1/spam/file-extensions/{id}", tag = "spam", params(("id" = String, Path)), request_body = FileExtensionPatch,
    responses((status = 200, body = FileExtension), (status = 400), (status = 403), (status = 502)))]
async fn patch_file_extension(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    body: TypedBody<FileExtensionPatch>,
) -> AppResult<Json<FileExtension>> {
    ensure_write(&op)?;
    let update = typed(body)?.to_native_update()?;
    audit::run(
        &state.db,
        &op,
        "spam.file-extension.update",
        &id,
        update.clone(),
        async {
            FileExtension::from_native(
                &native_update(&state.stalwart, SpamObject::Extension, &id, update).await?,
            )
            .map(Json)
        },
    )
    .await
}

#[utoipa::path(delete, path = "/api/v1/spam/file-extensions/{id}", tag = "spam", params(("id" = String, Path)),
    responses((status = 204), (status = 403), (status = 502)))]
async fn delete_file_extension(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<StatusCode> {
    ensure_write(&op)?;
    audit::run(
        &state.db,
        &op,
        "spam.file-extension.delete",
        &id,
        json!({}),
        native_delete(&state.stalwart, SpamObject::Extension, &id),
    )
    .await
}

#[utoipa::path(patch, path = "/api/v1/spam/dnsbl/settings", tag = "spam", request_body = DnsblSettingsPatch,
    responses((status = 200, body = DnsblView), (status = 400), (status = 403), (status = 502)))]
async fn patch_dnsbl_settings(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: TypedBody<DnsblSettingsPatch>,
) -> AppResult<Json<DnsblView>> {
    ensure_write(&op)?;
    let update = typed(body)?.to_native_update()?;
    audit::run(
        &state.db,
        &op,
        "spam.dnsbl-settings.update",
        "global",
        update.clone(),
        async {
            let value = native_update(
                &state.stalwart,
                SpamObject::DnsblSettings,
                SINGLETON_ID,
                update,
            )
            .await?;
            Ok(Json(DnsblView {
                configured: true,
                settings: Some(DnsblSettings::from_native(&value)?),
                native_defaults: DnsblSettings::native_defaults(),
                servers: project(
                    &load_all(&state.stalwart, "SpamDnsblServer", DNSBL_PROPERTIES).await?,
                    DnsblServer::from_native,
                )?,
            }))
        },
    )
    .await
}

#[utoipa::path(patch, path = "/api/v1/spam/classifier", tag = "spam", request_body = SpamClassifierPatch,
    responses((status = 200, body = ClassifierView), (status = 400), (status = 403), (status = 502)))]
async fn patch_spam_classifier(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: TypedBody<SpamClassifierPatch>,
) -> AppResult<Json<ClassifierView>> {
    ensure_write(&op)?;
    let update = typed(body)?.to_native_update()?;
    audit::run(
        &state.db,
        &op,
        "spam.classifier.update",
        "global",
        update.clone(),
        async {
            let value = native_update(
                &state.stalwart,
                SpamObject::Classifier,
                SINGLETON_ID,
                update,
            )
            .await?;
            Ok(Json(ClassifierView {
                configured: true,
                settings: Some(SpamClassifier::from_native(&value)?),
                native_defaults: SpamClassifier::native_defaults(),
            }))
        },
    )
    .await
}

#[utoipa::path(patch, path = "/api/v1/spam/pyzor", tag = "spam", request_body = SpamPyzorPatch,
    responses((status = 200, body = PyzorView), (status = 400), (status = 403), (status = 502)))]
async fn patch_spam_pyzor(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: TypedBody<SpamPyzorPatch>,
) -> AppResult<Json<PyzorView>> {
    ensure_write(&op)?;
    let update = typed(body)?.to_native_update()?;
    audit::run(
        &state.db,
        &op,
        "spam.pyzor.update",
        "global",
        update.clone(),
        async {
            let value =
                native_update(&state.stalwart, SpamObject::Pyzor, SINGLETON_ID, update).await?;
            Ok(Json(PyzorView {
                configured: true,
                settings: Some(SpamPyzor::from_native(&value)?),
                native_defaults: SpamPyzor::native_defaults(),
            }))
        },
    )
    .await
}

#[cfg(test)]
#[path = "../../tests/spam/rules_native.rs"]
mod native_tests;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::auth::Role;
    use crate::directory::Directory;
    use crate::stalwart::Stalwart;

    use super::*;

    include!("../../tests/spam/singletons_wire.rs");

    #[tokio::test]
    async fn collection_mutations_require_acknowledgement_and_fresh_matching_readback() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let stored = Arc::new(tokio::sync::Mutex::new(json!({})));
        let native = stored.clone();
        let fixture = axum::Router::new().route(
            "/jmap/",
            axum::routing::post(move |Json(request): Json<Value>| {
                let native = native.clone();
                async move {
                    let call = &request["methodCalls"][0];
                    let method = call[0].as_str().unwrap();
                    let body = &call[1];
                    let mut stored = native.lock().await;
                    let result = if let Some(create) = body["create"]["spam"].as_object() {
                        stored.as_object_mut().unwrap().clone_from(create);
                        stored["id"] = json!("owned");
                        json!({"created": {"spam": {"id": "owned"}}})
                    } else if let Some(update) = body["update"]["owned"].as_object() {
                        assert!(!update.contains_key("unknown"));
                        match update.get("description").and_then(Value::as_str) {
                            Some("no-ack") => json!({"updated": {"other": null}}),
                            Some("mismatch") => json!({"updated": {"owned": null}}),
                            Some("missing") => {
                                *stored = json!({});
                                json!({"updated": {"owned": null}})
                            }
                            _ => {
                                stored.as_object_mut().unwrap().extend(update.clone());
                                json!({"updated": {"owned": null}})
                            }
                        }
                    } else if body["destroy"] == json!(["owned"]) {
                        if stored["description"] == "still-present" {
                            json!({"destroyed": ["owned"]})
                        } else {
                            *stored = json!({});
                            json!({"destroyed": ["owned"]})
                        }
                    } else if stored["id"] == "owned" {
                        json!({"list": [stored.clone()]})
                    } else {
                        json!({"list": [], "notFound": ["owned"]})
                    };
                    Json(json!({"methodResponses": [[method, result, "0"]]}))
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let mut cfg = state().settings.stalwart.clone();
        cfg.base_url = format!("http://{address}").parse().unwrap();
        let client = Stalwart::new(&cfg).unwrap();
        for object in [
            SpamObject::Rule,
            SpamObject::Tag,
            SpamObject::DnsblServer,
            SpamObject::Extension,
        ] {
            let create = json!({"name": "EXAMPLE", "description": "Original", "enable": true});
            let fresh = native_create(&client, object, create).await.unwrap();
            assert_eq!(fresh["id"], "owned");
            stored.lock().await["unknown"] = json!({"preserve": true});
            let fresh = native_update(&client, object, "owned", json!({"enable": false}))
                .await
                .unwrap();
            assert_eq!(fresh["unknown"], json!({"preserve": true}));
            assert_eq!(fresh["description"], "Original");
            for description in ["no-ack", "mismatch"] {
                assert!(
                    native_update(
                        &client,
                        object,
                        "owned",
                        json!({"description": description})
                    )
                    .await
                    .is_err()
                );
            }
            stored.lock().await["description"] = json!("still-present");
            assert!(native_delete(&client, object, "owned").await.is_err());
            stored.lock().await["description"] = json!("Original");
            assert_eq!(
                native_delete(&client, object, "owned").await.unwrap(),
                StatusCode::NO_CONTENT
            );
            assert!(
                native_create(&client, object, json!({"description": "Original"}))
                    .await
                    .is_ok()
            );
            assert!(
                native_update(&client, object, "owned", json!({"description": "missing"}))
                    .await
                    .is_err()
            );
        }
        server.abort();
    }

    #[test]
    fn readback_comparison_normalizes_floats_but_not_large_integer_counters() {
        assert!(confirms(&json!({"score": 2}), &json!({"score": 2.0})));
        assert!(!confirms(
            &json!({"enable": true}),
            &json!({"enable": false})
        ));
        assert!(!confirms(
            &json!({"count": 9_007_199_254_740_992_u64}),
            &json!({"count": 9_007_199_254_740_993_u64})
        ));
        assert!(confirms(
            &json!({"parameters": {"alpha": 2}}),
            &json!({"parameters": {"alpha": 2.0}})
        ));
    }

    #[tokio::test]
    async fn every_spam_mutation_requires_manage_spam_before_parsing_or_upstream_access() {
        fn invalid<T>() -> TypedBody<T> {
            Err(axum::extract::rejection::MissingJsonContentType::default().into())
        }
        fn forbidden<T: std::fmt::Debug>(result: AppResult<T>) {
            assert_eq!(result.unwrap_err().code(), "auth.forbidden");
        }
        for role in Role::all() {
            if role.allows(Capability::ManageSpam) {
                continue;
            }
            let state = state();
            forbidden(create_spam_rule(State(state.clone()), operator(role), invalid()).await);
            forbidden(create_spam_tag(State(state.clone()), operator(role), invalid()).await);
            forbidden(create_dnsbl_server(State(state.clone()), operator(role), invalid()).await);
            forbidden(create_file_extension(State(state.clone()), operator(role), invalid()).await);
            forbidden(
                patch_spam_tag(
                    State(state.clone()),
                    operator(role),
                    Path("owned".into()),
                    invalid(),
                )
                .await,
            );
            forbidden(
                patch_dnsbl_server(
                    State(state.clone()),
                    operator(role),
                    Path("owned".into()),
                    invalid(),
                )
                .await,
            );
            forbidden(
                patch_file_extension(
                    State(state.clone()),
                    operator(role),
                    Path("owned".into()),
                    invalid(),
                )
                .await,
            );
            forbidden(patch_dnsbl_settings(State(state.clone()), operator(role), invalid()).await);
            forbidden(patch_spam_classifier(State(state.clone()), operator(role), invalid()).await);
            forbidden(patch_spam_pyzor(State(state.clone()), operator(role), invalid()).await);
            forbidden(
                delete_spam_rule(State(state.clone()), operator(role), Path("owned".into())).await,
            );
            forbidden(
                delete_spam_tag(State(state.clone()), operator(role), Path("owned".into())).await,
            );
            forbidden(
                delete_dnsbl_server(State(state.clone()), operator(role), Path("owned".into()))
                    .await,
            );
            forbidden(
                delete_file_extension(State(state.clone()), operator(role), Path("owned".into()))
                    .await,
            );
        }
    }

    struct RuleWireFixture {
        state: Arc<AdminState>,
        native: Arc<tokio::sync::Mutex<Value>>,
        server: tokio::task::JoinHandle<()>,
    }

    async fn rule_wire_fixture(original: Value, db: sqlx::PgPool) -> RuleWireFixture {
        let native = Arc::new(tokio::sync::Mutex::new(original));
        let stored = native.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let fixture = axum::Router::new().route(
            "/jmap/",
            axum::routing::post(move |Json(request): Json<Value>| {
                let stored = stored.clone();
                async move {
                    let call = &request["methodCalls"][0];
                    let method = call[0].as_str().unwrap();
                    let mut value = stored.lock().await;
                    let result = if method.ends_with("/set") {
                        let update = call[1]["update"]["rule"].as_object().unwrap();
                        assert!(update.keys().all(|key| {
                            ["enable", "priority", "description"].contains(&key.as_str())
                        }));
                        match update.get("priority").and_then(Value::as_i64) {
                            Some(1) => json!({"updated": {"other": null}}),
                            Some(2) => {
                                json!({"notUpdated": {"rule": {"type": "invalidProperties"}}})
                            }
                            Some(7) => json!({"updated": {"rule": null}}),
                            _ => {
                                value.as_object_mut().unwrap().extend(update.clone());
                                json!({"updated": {"rule": null}})
                            }
                        }
                    } else {
                        assert_eq!(call[1]["ids"], json!(["rule"]));
                        match value["priority"].as_i64() {
                            Some(3) => json!({"list": []}),
                            Some(4) => json!({}),
                            Some(5) => json!({"list": [{"id": "other"}]}),
                            Some(6) => json!({"list": [{"id": "rule"}]}),
                            _ => json!({"list": [value.clone()]}),
                        }
                    };
                    Json(json!({"methodResponses": [[method, result, "0"]]}))
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let mut state = Arc::try_unwrap(state()).ok().unwrap();
        state.db = db;
        state.settings.stalwart.base_url = format!("http://{address}").parse().unwrap();
        state.stalwart = Stalwart::new(&state.settings.stalwart).unwrap();
        RuleWireFixture {
            state: Arc::new(state),
            native,
            server,
        }
    }

    async fn rule_patch_database() -> (sqlx::PgPool, sqlx::PgPool, String) {
        let url =
            std::env::var("DATABASE_URL").expect("DATABASE_URL is required for rule patch proof");
        let options: sqlx::postgres::PgConnectOptions = url.parse().unwrap();
        let admin = sqlx::PgPool::connect_with(options.clone()).await.unwrap();
        let schema = format!(
            "spam_{}",
            crate::auth::random_token()
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
        )
        .to_lowercase();
        // Schema is generated from a fixed prefix and ASCII alphanumerics.
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&admin)
            .await
            .unwrap();
        let search_path = schema.clone();
        let db = sqlx::postgres::PgPoolOptions::new()
            .after_connect(move |connection, _| {
                let sql = format!("SET search_path TO {search_path}");
                Box::pin(async move {
                    // search_path contains only the generated ASCII-alphanumeric schema.
                    sqlx::query(sqlx::AssertSqlSafe(sql))
                        .execute(connection)
                        .await?;
                    Ok(())
                })
            })
            .connect_with(options)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        (db, admin, schema)
    }

    #[tokio::test]
    async fn rule_patch_wire_readback_and_audit_fail_closed() {
        let (db, admin, schema) = rule_patch_database().await;
        let original = json!({"id": "rule", "@type": "Header", "name": "EXAMPLE", "description": "Example", "priority": 500, "enable": true, "condition": {"match": {}, "else": "true"}, "unknown": {"keep": true}, "subjects": ["unchanged"]});
        let RuleWireFixture {
            state,
            native,
            server,
        } = rule_wire_fixture(original.clone(), db.clone()).await;
        for role in Role::all() {
            if !role.allows(Capability::ManageSpam) {
                let error = patch_spam_rule(
                    State(state.clone()),
                    operator(role),
                    Path("rule".into()),
                    Ok(Json(
                        serde_json::from_value(json!({"enable": false})).unwrap(),
                    )),
                )
                .await
                .unwrap_err();
                assert_eq!(error.code(), "auth.forbidden");
            }
        }
        let fresh = patch_spam_rule(
            State(state.clone()),
            operator(Role::ServerAdmin),
            Path("rule".into()),
            Ok(Json(
                serde_json::from_value(json!({"enable": false, "description": null})).unwrap(),
            )),
        )
        .await
        .unwrap()
        .0;
        assert!(!fresh.enable);
        assert_eq!(fresh.description, None);
        let stored = native.lock().await.clone();
        for key in [
            "@type",
            "name",
            "condition",
            "unknown",
            "subjects",
            "priority",
        ] {
            assert_eq!(stored[key], original[key], "untouched {key}");
        }
        for priority in 1..=7 {
            if priority == 7 {
                *native.lock().await = original.clone();
            }
            let result = patch_spam_rule(
                State(state.clone()),
                operator(Role::Admin),
                Path("rule".into()),
                Ok(Json(
                    serde_json::from_value(json!({"priority": priority})).unwrap(),
                )),
            )
            .await;
            assert!(
                result.is_err(),
                "must not report success for failure mode {priority}"
            );
        }
        let outcomes: Vec<String> = sqlx::query_scalar(
            "SELECT outcome FROM audit_log WHERE action = 'spam.rule.update' ORDER BY id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            outcomes,
            [
                "ok", "error", "error", "error", "error", "error", "error", "error"
            ]
        );
        server.abort();
        db.close().await;
        // Schema is generated from a fixed prefix and ASCII alphanumerics.
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(&admin)
            .await
            .unwrap();
        admin.close().await;
    }

    #[tokio::test]
    async fn configured_native_singletons_use_the_wire_id_for_reads_and_writes() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let fixture = axum::Router::new().route(
            "/jmap/",
            axum::routing::post(|Json(request): Json<Value>| async move {
                let call = &request["methodCalls"][0];
                let method = call[0].as_str().unwrap();
                // This literal is the pinned native Id::singleton().as_string() contract,
                // independent of the panel constant under test.
                let result = if method == "x:Unconfigured/get" {
                    json!({"list": [], "notFound": ["singleton"]})
                } else if method == "x:Malformed/get" {
                    json!({})
                } else if method == "x:WrongId/get" {
                    json!({"list": [{"id": "other"}], "notFound": []})
                } else if method.ends_with("/set") {
                    if call[1]["update"].get("singleton").is_some() {
                        json!({"updated": {"singleton": null}})
                    } else {
                        json!({"notUpdated": {"invalid": {"type": "notFound"}}})
                    }
                } else if call[1]["ids"] == json!(["singleton"]) {
                    json!({"list": [{"id": "singleton", "enable": true}], "notFound": []})
                } else {
                    json!({"list": [], "notFound": call[1]["ids"]})
                };
                Json(json!({"methodResponses": [[method, result, "0"]]}))
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
        let mut cfg = state().settings.stalwart.clone();
        cfg.base_url = format!("http://{address}").parse().unwrap();
        let client = Stalwart::new(&cfg).unwrap();
        for object in [
            "SpamSettings",
            "SpamDnsblSettings",
            "SpamClassifier",
            "SpamPyzor",
            "SpamAi",
        ] {
            let value = client.manage_singleton(object, &["enable"]).await.unwrap();
            assert_eq!(
                value.unwrap()["id"],
                "singleton",
                "configured {object} must be read"
            );
        }
        client
            .manage_set(
                "SpamSettings",
                json!({"update": {SINGLETON_ID: {"enable": true}}}),
            )
            .await
            .expect("native singleton update must address the valid wire id");
        assert!(
            client
                .manage_singleton("Unconfigured", &[])
                .await
                .unwrap()
                .is_none()
        );
        assert!(client.manage_singleton("Malformed", &[]).await.is_err());
        assert!(client.manage_singleton("WrongId", &[]).await.is_err());
        server.abort();
    }

    fn state() -> Arc<AdminState> {
        let settings = crate::config::test_settings();
        let stalwart = Stalwart::new(&settings.stalwart).unwrap();
        Arc::new(AdminState {
            stalwart,
            directory: Directory::default(),
            metrics: Arc::new(
                crate::metrics::Metrics::new(
                    &settings.stalwart.metrics,
                    &settings.stalwart,
                    Stalwart::new(&settings.stalwart).unwrap(),
                )
                .unwrap(),
            ),
            local_admin: None,
            sso: None,
            login_limiter: crate::auth::local::LoginLimiter::default(),
            db: sqlx::postgres::PgPoolOptions::new()
                .connect_lazy_with(sqlx::postgres::PgConnectOptions::new()),
            settings,
        })
    }

    fn operator(role: Role) -> Operator {
        Operator {
            delegation: None,
            user_id: 0,
            login: "tester".into(),
            name: "Tester".into(),
            role,
            csrf_token: "csrf".into(),
            ip: None,
        }
    }

    fn body() -> SpamSettings {
        SpamSettings {
            enable: true,
            trust_contacts: true,
            trust_replies: true,
            greylist_for_ms: Some(300_000),
            score_spam: 5.0,
            score_reject: 10.0,
            score_discard: 15.0,
            spam_filter_rules_url: None,
        }
    }

    #[tokio::test]
    async fn mail_support_may_not_read_spam_settings() {
        let error = spam_settings(State(state()), operator(Role::MailSupport))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "auth.forbidden");
    }

    #[tokio::test]
    async fn single_model_view_is_explicitly_unsupported_and_still_authorized() {
        use axum::response::IntoResponse as _;

        let error = spam_llm(State(state()), operator(Role::Operator))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "spam.llm_unsupported");
        assert_eq!(error.into_response().status(), StatusCode::NOT_IMPLEMENTED);
        let denied = spam_llm(State(state()), operator(Role::MailSupport))
            .await
            .unwrap_err();
        assert_eq!(denied.code(), "auth.forbidden");
    }

    #[tokio::test]
    async fn operator_may_read_without_writing() {
        // The read passes the role gate and fails only on the unreachable server: the
        // operator is allowed, and no fake value is returned in its place.
        let read = spam_settings(State(state()), operator(Role::Operator)).await;
        assert_eq!(read.unwrap_err().code(), "stalwart.unavailable");

        let write = save_spam_settings(State(state()), operator(Role::Operator), Json(body()))
            .await
            .unwrap_err();
        assert_eq!(write.code(), "auth.forbidden");
    }

    #[tokio::test]
    async fn admin_may_read_and_write() {
        // Admin reaches Stalwart (and fails there, which proves the role gate passed).
        let read = spam_settings(State(state()), operator(Role::Admin)).await;
        assert_eq!(read.unwrap_err().code(), "stalwart.unavailable");

        // The write passes the role gate and the validation, then fails on the unreachable
        // server (the audit insert without a database reports it as internal): either way it
        // is not a role refusal, which is what this test pins.
        let write = save_spam_settings(State(state()), operator(Role::Admin), Json(body())).await;
        assert_ne!(write.unwrap_err().code(), "auth.forbidden");
    }

    #[tokio::test]
    async fn invalid_settings_are_rejected_before_any_write() {
        let mut invalid = body();
        invalid.score_spam = 500.0;
        let error = save_spam_settings(State(state()), operator(Role::Admin), Json(invalid))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "spam.score_range");
    }
}
