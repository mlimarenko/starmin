//! Native domain settings and public DKIM metadata.

use std::{collections::HashSet, sync::Arc};

use axum::{
    Json, Router,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    routing::{get, patch},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::{OpenApi, ToSchema};

use crate::{
    app::AdminState,
    audit,
    auth::{Capability, Operator},
    error::{AppError, AppResult},
    server::operations::native_id,
    stalwart::Stalwart,
};

const DOMAIN_PROPERTIES: &[&str] = &["name", "description", "enable", "dkimManagement"];
const DKIM_PROPERTIES: &[&str] = &[
    "@type",
    "domainId",
    "selector",
    "stage",
    "createdAt",
    "nextTransitionAt",
];
const PAGE: usize = 250;
const MAX_ITEMS: usize = 10_000;

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/admin/domains", get(inventory).post(create))
        .route("/admin/domains/{id}", patch(update))
        .route("/admin/domains/{id}/dns-zone", get(dns_zone))
}

#[derive(OpenApi)]
#[openapi(
    paths(inventory, create, update, dns_zone),
    components(schemas(
        DomainInventory,
        NativeDomain,
        DomainDnsZone,
        DkimSignatureView,
        CreateDomain,
        UpdateDomain,
        DkimRsaSizeChange,
        DkimPolicy,
        RsaKeySize
    ))
)]
pub(crate) struct Api;

#[derive(Debug, Serialize, ToSchema)]
struct DomainInventory {
    domains: Vec<NativeDomain>,
    signatures: Vec<DkimSignatureView>,
}

#[derive(Debug, Serialize, ToSchema)]
struct NativeDomain {
    id: String,
    name: String,
    description: Option<String>,
    /// Stored registry flag, not an observation of mail handling or sign-in.
    enabled: bool,
    dkim: DkimPolicy,
}

#[derive(Debug, Serialize, ToSchema)]
struct DomainDnsZone {
    name: String,
    zone_file: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
enum RsaKeySize {
    Rsa2048,
    Rsa3072,
    Rsa4096,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(tag = "mode", rename_all = "snake_case")]
enum DkimPolicy {
    Manual,
    Automatic { rsa_key_size: RsaKeySize },
}

impl DkimPolicy {
    fn from_native(value: &Value) -> AppResult<Self> {
        match text(value, "@type")? {
            "Manual" => Ok(Self::Manual),
            "Automatic" => Ok(Self::Automatic {
                rsa_key_size: serde_json::from_value(value["rsaKeySize"].clone())
                    .map_err(|_| malformed())?,
            }),
            _ => Err(malformed()),
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct CreateDomain {
    name: String,
    description: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct UpdateDomain {
    /// Expected name of the selected native domain.
    name: String,
    /// Empty text clears the stored description.
    description: Option<String>,
    /// Set the registry flag to true. False leaves the flag unchanged.
    #[serde(default)]
    enable: bool,
    /// Change the RSA size for future keys in an existing automatic policy.
    dkim_rsa_size: Option<DkimRsaSizeChange>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct DkimRsaSizeChange {
    expected: RsaKeySize,
    size: RsaKeySize,
}

#[derive(Debug, Serialize, ToSchema)]
struct DkimSignatureView {
    id: String,
    domain_id: String,
    algorithm: String,
    selector: String,
    stage: String,
    created_at: String,
    next_transition_at: Option<String>,
}

fn malformed() -> AppError {
    AppError::upstream("Malformed native domain inventory response")
}

fn text<'a>(v: &'a Value, key: &str) -> AppResult<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(malformed)
}

fn optional(v: &Value, key: &str) -> AppResult<Option<String>> {
    match v.get(key) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(malformed()),
    }
}

fn domain(v: &Value) -> AppResult<NativeDomain> {
    Ok(NativeDomain {
        id: text(v, "id")?.into(),
        name: text(v, "name")?.into(),
        description: optional(v, "description")?,
        enabled: v
            .get("enable")
            .and_then(Value::as_bool)
            .ok_or_else(malformed)?,
        dkim: DkimPolicy::from_native(&v["dkimManagement"])?,
    })
}

fn signature(v: &Value) -> AppResult<DkimSignatureView> {
    Ok(DkimSignatureView {
        id: text(v, "id")?.into(),
        domain_id: text(v, "domainId")?.into(),
        algorithm: text(v, "@type")?.into(),
        selector: text(v, "selector")?.into(),
        stage: text(v, "stage")?.into(),
        created_at: text(v, "createdAt")?.into(),
        next_transition_at: optional(v, "nextTransitionAt")?,
    })
}

async fn load(stalwart: &Stalwart, object: &str, properties: &[&str]) -> AppResult<Vec<Value>> {
    let mut ids = Vec::<String>::new();
    let mut seen = HashSet::new();
    let mut total = None;
    loop {
        let response = stalwart
            .manage_bounded(
                &format!("x:{object}/query"),
                json!({
                    "filter": {}, "calculateTotal": true, "position": ids.len(), "limit": PAGE,
                    "sort": [{"property": "id", "isAscending": true}]
                }),
            )
            .await?;
        let count = response
            .get("total")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n <= MAX_ITEMS)
            .ok_or_else(malformed)?;
        if total.is_some_and(|n| n != count)
            || response.get("position").and_then(Value::as_u64) != Some(ids.len() as u64)
        {
            return Err(malformed());
        }
        total = Some(count);
        let page = response
            .get("ids")
            .and_then(Value::as_array)
            .ok_or_else(malformed)?;
        if page.len() > PAGE
            || ids.len() + page.len() > count
            || (page.is_empty() && ids.len() < count)
        {
            return Err(malformed());
        }
        for id in page {
            let id = id
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(malformed)?;
            if !seen.insert(id.to_owned()) {
                return Err(malformed());
            }
            ids.push(id.to_owned());
        }
        if ids.len() == count {
            break;
        }
    }
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(PAGE) {
        let response = stalwart
            .manage_bounded(
                &format!("x:{object}/get"),
                json!({"ids":chunk,"properties":properties}),
            )
            .await?;
        let rows = response
            .get("list")
            .and_then(Value::as_array)
            .ok_or_else(malformed)?;
        if !response
            .get("notFound")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
            || rows.len() != chunk.len()
        {
            return Err(malformed());
        }
        let mut found = HashSet::new();
        for row in rows {
            let id = text(row, "id")?;
            if !chunk.iter().any(|requested| requested == id) || !found.insert(id) {
                return Err(malformed());
            }
            out.push(row.clone());
        }
    }
    Ok(out)
}

#[utoipa::path(get, path = "/api/v1/admin/domains", tag = "domains", operation_id = "native_domain_inventory",
    responses((status = 200, body = DomainInventory), (status = 403), (status = 502)))]
async fn inventory(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<DomainInventory>> {
    op.require(Capability::ViewServer)?;
    audit::run(
        &state.db,
        &op,
        "domains.inventory.read",
        "global",
        json!({}),
        async { Ok(Json(read_inventory(&state.stalwart).await?)) },
    )
    .await
}

#[utoipa::path(get, path = "/api/v1/admin/domains/{id}/dns-zone", tag = "domains",
    operation_id = "native_domain_dns_zone", params(("id" = String, Path)),
    responses((status = 200, body = DomainDnsZone), (status = 400), (status = 403), (status = 404), (status = 502)))]
async fn dns_zone(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<DomainDnsZone>> {
    op.require(Capability::ViewServer)?;
    if !native_id(&id) {
        return Err(invalid());
    }
    audit::run(
        &state.db,
        &op,
        "domains.dns_zone.read",
        &id,
        json!({}),
        async {
            let row =
                read_domain_properties(&state.stalwart, &id, &["name", "dnsZoneFile"]).await?;
            Ok(Json(DomainDnsZone {
                name: text(&row, "name")?.into(),
                zone_file: row["dnsZoneFile"].as_str().ok_or_else(malformed)?.into(),
            }))
        },
    )
    .await
}

#[utoipa::path(post, path = "/api/v1/admin/domains", tag = "domains", operation_id = "native_domain_create",
    request_body = CreateDomain, responses((status = 201, body = NativeDomain), (status = 400), (status = 403), (status = 409)))]
async fn create(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: Result<Json<CreateDomain>, JsonRejection>,
) -> AppResult<(StatusCode, Json<NativeDomain>)> {
    op.require(Capability::ManageServer)?;
    let Json(request) = body.map_err(|_| invalid())?;
    let name = domain_name(&request.name)?;
    let description = description(request.description.as_deref().unwrap_or_default())?;
    audit::run(&state.db, &op, "domains.create", &name, json!({}), async {
        let stored = state
            .stalwart
            .manage_set(
                "Domain",
                json!({"create":{"new":{
                    "name":name, "description":description, "enable":false,
                    "dkimManagement":{"@type":"Manual"},
                    "dnsManagement":{"@type":"Manual"},
                    "certificateManagement":{"@type":"Manual"}
                }}}),
            )
            .await
            .map_err(write_error)?;
        state.directory.invalidate().await;
        let id = stored["created"]["new"]["id"]
            .as_str()
            .filter(|id| native_id(id))
            .ok_or_else(unconfirmed)?;
        let actual = read_domain(&state.stalwart, id)
            .await
            .map_err(|_| unconfirmed())?;
        if actual.name != name
            || actual.description.as_deref() != description
            || actual.enabled
            || actual.dkim != DkimPolicy::Manual
        {
            return Err(unconfirmed());
        }
        Ok((StatusCode::CREATED, Json(actual)))
    })
    .await
}

#[utoipa::path(patch, path = "/api/v1/admin/domains/{id}", tag = "domains", operation_id = "native_domain_update",
    params(("id" = String, Path)), request_body = UpdateDomain,
    responses((status = 200, body = NativeDomain), (status = 400), (status = 403), (status = 404), (status = 409)))]
async fn update(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    body: Result<Json<UpdateDomain>, JsonRejection>,
) -> AppResult<Json<NativeDomain>> {
    op.require(Capability::ManageServer)?;
    let Json(request) = body.map_err(|_| invalid())?;
    if !native_id(&id)
        || (request.description.is_none() && !request.enable && request.dkim_rsa_size.is_none())
    {
        return Err(invalid());
    }
    let name = domain_name(&request.name)?;
    audit::run(
        &state.db,
        &op,
        "domains.update",
        &name,
        json!({"id":id, "enable":request.enable, "dkim_rsa_size":request.dkim_rsa_size}),
        async {
            let current = read_domain(&state.stalwart, &id).await?;
            let changes = domain_changes(&current, &name, &request)?;
            if changes.is_empty() {
                return Ok(Json(current));
            }
            state
                .stalwart
                .manage_set("Domain", json!({"update":{(&id):changes}}))
                .await
                .map_err(write_error)?;
            state.directory.invalidate().await;
            let actual = read_domain(&state.stalwart, &id)
                .await
                .map_err(|_| unconfirmed())?;
            if actual.name != name
                || !domain_changes(&actual, &name, &request).is_ok_and(|fields| fields.is_empty())
            {
                return Err(unconfirmed());
            }
            Ok(Json(actual))
        },
    )
    .await
}

fn domain_changes(
    current: &NativeDomain,
    name: &str,
    request: &UpdateDomain,
) -> AppResult<Map<String, Value>> {
    if current.name != name {
        return Err(changed());
    }
    let mut changes = Map::new();
    if let Some(value) = request.description.as_deref() {
        let value = description(value)?;
        if value != current.description.as_deref() {
            changes.insert("description".into(), json!(value));
        }
    }
    if request.enable && !current.enabled {
        changes.insert("enable".into(), Value::Bool(true));
    }
    if let Some(change) = request.dkim_rsa_size {
        let DkimPolicy::Automatic { rsa_key_size } = current.dkim else {
            return Err(changed());
        };
        if rsa_key_size != change.size {
            if rsa_key_size != change.expected {
                return Err(changed());
            }
            changes.insert("dkimManagement/rsaKeySize".into(), json!(change.size));
        }
    }
    Ok(changes)
}

async fn read_domain(stalwart: &Stalwart, id: &str) -> AppResult<NativeDomain> {
    domain(&read_domain_properties(stalwart, id, DOMAIN_PROPERTIES).await?)
}

async fn read_domain_properties(
    stalwart: &Stalwart,
    id: &str,
    properties: &[&str],
) -> AppResult<Value> {
    let response = stalwart
        .manage_bounded("x:Domain/get", json!({"ids":[id],"properties":properties}))
        .await?;
    let missing = response["notFound"].as_array().ok_or_else(malformed)?;
    let list = response["list"].as_array().ok_or_else(malformed)?;
    match list.as_slice() {
        [row] if missing.is_empty() && row["id"].as_str() == Some(id) => Ok(row.clone()),
        [] if missing.as_slice() == [json!(id)] => Err(AppError::NotFound("domain")),
        _ => Err(malformed()),
    }
}

fn domain_name(value: &str) -> AppResult<String> {
    let value = value.trim();
    if value.len() > 253
        || !value.contains('.')
        || !value.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err(invalid());
    }
    Ok(value.to_ascii_lowercase())
}

fn description(value: &str) -> AppResult<Option<&str>> {
    let value = value.trim();
    if value.len() > 4096
        || value
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(invalid());
    }
    Ok((!value.is_empty()).then_some(value))
}

fn invalid() -> AppError {
    AppError::invalid("domains.invalid", "Invalid domain settings")
}

fn changed() -> AppError {
    AppError::conflict(
        "domains.changed",
        "The selected domain changed; read it again",
    )
}

fn unconfirmed() -> AppError {
    AppError::conflict(
        "domains.save_unknown",
        "The change may have been stored; read the domain before retrying",
    )
}

fn write_error(error: AppError) -> AppError {
    match error {
        AppError::Upstream(_) => unconfirmed(),
        error => error,
    }
}

async fn read_inventory(stalwart: &Stalwart) -> AppResult<DomainInventory> {
    let mut domains = load(stalwart, "Domain", DOMAIN_PROPERTIES)
        .await?
        .iter()
        .map(domain)
        .collect::<AppResult<Vec<_>>>()?;
    let mut signatures = load(stalwart, "DkimSignature", DKIM_PROPERTIES)
        .await?
        .iter()
        .map(signature)
        .collect::<AppResult<Vec<_>>>()?;
    domains.sort_by(|a, b| a.name.cmp(&b.name));
    signatures.sort_by(|a, b| (&a.domain_id, &a.selector).cmp(&(&b.domain_id, &b.selector)));
    Ok(DomainInventory {
        domains,
        signatures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, routing::post};
    use tokio::sync::Mutex;

    #[test]
    fn projects_only_public_fields_and_rejects_malformed_rows() {
        let d = domain(
            &json!({"id":"a","name":"example.com","description":null,"enable":true,
            "dkimManagement":{"@type":"Automatic","rsaKeySize":"rsa2048"}}),
        )
        .unwrap();
        let s = signature(&json!({"id":"b","domainId":"a","@type":"Dkim1Ed25519Sha256","selector":"mail","stage":"Active","createdAt":"2026-01-01T00:00:00Z","nextTransitionAt":null,"unrequested":"never-return"})).unwrap();
        let value = serde_json::to_value(DomainInventory {
            domains: vec![d],
            signatures: vec![s],
        })
        .unwrap();
        assert_eq!(value["signatures"][0]["selector"], "mail");
        assert_eq!(value["domains"][0]["dkim"]["rsa_key_size"], "rsa2048");
        assert!(value["signatures"][0].get("unrequested").is_none());
        assert!(signature(&json!({"id":"b"})).is_err());
        assert!(domain(&json!({"id":"a","name":"example.com"})).is_err());
        assert!(!DKIM_PROPERTIES.contains(&"privateKey"));
    }

    #[test]
    fn domain_patch_limits_properties_to_the_supported_edits() {
        let current = NativeDomain {
            id: "b".into(),
            name: "example.com".into(),
            description: None,
            enabled: false,
            dkim: DkimPolicy::Automatic {
                rsa_key_size: RsaKeySize::Rsa2048,
            },
        };
        let request: UpdateDomain = serde_json::from_value(json!({
            "name":"example.com","enable":true,"description":"Updated"
        }))
        .unwrap();
        assert_eq!(
            domain_changes(&current, &request.name, &request).unwrap(),
            json!({"enable":true,"description":"Updated"})
                .as_object()
                .unwrap()
                .clone()
        );
        assert!(domain_changes(&current, "example.org", &request).is_err());
        for unsupported in [
            json!({"name":"example.com","enabled":false}),
            json!({"name":"example.com","dkim":{"mode":"manual"}}),
            json!({"name":"example.com","dkim_rsa_size":{"expected":"rsa2048","size":"rsa1024"}}),
            json!({"name":"example.com","dkim_rsa_size":{"expected":"rsa2048","size":"rsa4096","mode":"manual"}}),
        ] {
            assert!(serde_json::from_value::<UpdateDomain>(unsupported).is_err());
        }
    }

    #[test]
    fn dkim_size_change_patches_one_leaf_of_the_expected_automatic_policy() {
        let mut current = NativeDomain {
            id: "b".into(),
            name: "example.com".into(),
            description: None,
            enabled: false,
            dkim: DkimPolicy::Automatic {
                rsa_key_size: RsaKeySize::Rsa2048,
            },
        };
        let request: UpdateDomain = serde_json::from_value(json!({
            "name":"example.com", "dkim_rsa_size":{"expected":"rsa2048", "size":"rsa4096"}
        }))
        .unwrap();
        let changed = domain_changes(&current, &request.name, &request).unwrap();
        assert_eq!(
            json!(changed),
            json!({"dkimManagement/rsaKeySize":"rsa4096"})
        );
        current.dkim = DkimPolicy::Automatic {
            rsa_key_size: RsaKeySize::Rsa3072,
        };
        assert!(domain_changes(&current, &request.name, &request).is_err());
        current.dkim = DkimPolicy::Manual;
        assert!(domain_changes(&current, &request.name, &request).is_err());
        current.dkim = DkimPolicy::Automatic {
            rsa_key_size: RsaKeySize::Rsa4096,
        };
        assert!(
            domain_changes(&current, &request.name, &request)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn inventory_reads_explicit_native_properties() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured = calls.clone();
        let app = Router::new().route("/jmap/", post(move |Json(request): Json<Value>| {
            let captured = captured.clone();
            async move {
                let call = request["methodCalls"][0].clone();
                let method = call[0].as_str().unwrap();
                let response = match method {
                    "x:Domain/query" => json!({"position":0,"total":1,"ids":["a"]}),
                    "x:Domain/get" => json!({"list":[{"id":"a","name":"example.com","description":null,"enable":true,"dkimManagement":{"@type":"Manual"}}],"notFound":[]}),
                    "x:DkimSignature/query" => json!({"position":0,"total":1,"ids":["b"]}),
                    "x:DkimSignature/get" => json!({"list":[{"id":"b","domainId":"a","@type":"Dkim1Ed25519Sha256","selector":"mail","stage":"Active","createdAt":"2026-01-01T00:00:00Z","nextTransitionAt":null}],"notFound":[]}),
                    _ => panic!("unexpected method"),
                };
                captured.lock().await.push(call.clone());
                Json(json!({"methodResponses":[[method,response,"0"]]}))
            }
        }));
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut settings = crate::config::test_settings().stalwart;
        settings.base_url = format!("http://{address}").parse().unwrap();
        let result = read_inventory(&Stalwart::new(&settings).unwrap())
            .await
            .unwrap();
        assert_eq!(result.domains[0].name, "example.com");
        assert_eq!(result.signatures[0].selector, "mail");
        let calls = calls.lock().await;
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[1][1]["properties"], json!(DOMAIN_PROPERTIES));
        assert_eq!(calls[3][1]["properties"], json!(DKIM_PROPERTIES));
        task.abort();
    }
}
