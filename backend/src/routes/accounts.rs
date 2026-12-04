//! Mailboxes: list, details, create, edit, password, lock, delete.

use std::collections::BTreeSet;
use std::future::Future;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::{IntoParams, OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, Operator};
use crate::directory::{Domains, addresses_of, alias_addresses, split_address};
use crate::error::{AppError, AppResult};
use crate::page::Page;
use crate::routes::queue::recipient_pointer;
use crate::table_query::{
    FacetQuery, SortDirection, SortValue, TableFacetOption, TableFacetPage, TableParams, TableSpec,
    array_cell, array_sort_value, facet, facet_page, matches as table_matches, needle,
    parse_filters, parse_sort, search_options, sort_rows,
};

/// Permissions removed by a lock: sign-in and sending. Receiving mail continues.
const LOCK_PERMISSIONS: [&str; 2] = ["authenticate", "emailSend"];
const MIN_PASSWORD_LEN: usize = 8;

/// Visible, filterable, sortable and facetable columns of the mailbox table.
const COLUMNS: &[&str] = &[
    "email",
    "description",
    "used_bytes",
    "aliases",
    "domain",
    "locked",
];

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/domains", get(domains))
        .route("/accounts", get(list).post(create))
        .route("/accounts/facets", get(account_facets))
        .route("/accounts/bulk", post(bulk))
        .route("/accounts/{id}", get(details).patch(update).delete(delete))
        .route("/accounts/{id}/password", put(set_password))
        .route("/accounts/{id}/lock", put(set_lock))
}

#[derive(OpenApi)]
#[openapi(
    paths(domains, list, account_facets, details, create, update, set_password, set_lock, delete, bulk),
    components(schemas(Page<AccountSummary>, TableFacetPage, TableFacetOption))
)]
pub(crate) struct Api;

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Domain {
    pub(crate) id: String,
    pub(crate) name: String,
}

#[utoipa::path(get, path = "/api/v1/domains", tag = "accounts", responses((status = 200, body = [Domain])))]
pub(crate) async fn domains(
    State(state): State<Arc<AdminState>>,
    op: Operator,
) -> AppResult<Json<Vec<Domain>>> {
    op.require(Capability::ViewDirectory)?;
    let domains = state.directory.domains(&state.stalwart).await?;
    let mut out: Vec<Domain> = domains
        .into_iter()
        .map(|(id, name)| Domain { id, name })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(out))
}

#[derive(Debug, Serialize, Deserialize, ToSchema, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccountKind {
    User,
    Group,
}

impl AccountKind {
    fn from_native(account: &Value) -> Option<Self> {
        // Groups keep the shared-mailbox workflow. Calendar resources own a separate route.
        match account.get("@type").and_then(Value::as_str) {
            Some("User") => Some(Self::User),
            Some("Group") => Some(Self::Group),
            _ => None,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct AccountSummary {
    pub(crate) id: String,
    pub(crate) email: String,
    pub(crate) domain: String,
    pub(crate) description: Option<String>,
    pub(crate) kind: AccountKind,
    pub(crate) used_bytes: u64,
    /// Disk quota in bytes; absent means unlimited.
    pub(crate) quota_bytes: Option<u64>,
    /// Sign-in and sending are disabled.
    pub(crate) locked: bool,
    pub(crate) aliases: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct AccountDetail {
    #[serde(flatten)]
    pub(crate) summary: AccountSummary,
    pub(crate) created_at: Option<DateTime<Utc>>,
    /// A primary password is set (its value is never shown).
    pub(crate) has_password: bool,
    /// App passwords and API keys the user created.
    pub(crate) app_credentials: u32,
    /// Mailing lists that contain an address of this mailbox.
    pub(crate) lists: Vec<ListRef>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ListRef {
    pub(crate) id: String,
    pub(crate) email: String,
}

fn summary(v: &Value, domains: &Domains, kind: AccountKind) -> AccountSummary {
    AccountSummary {
        id: v["id"].as_str().unwrap_or_default().to_owned(),
        email: v["emailAddress"].as_str().unwrap_or_default().to_owned(),
        domain: v["domainId"]
            .as_str()
            .and_then(|d| domains.get(d))
            .cloned()
            .unwrap_or_default(),
        description: v["description"].as_str().map(str::to_owned),
        kind,
        used_bytes: v["usedDiskQuota"].as_u64().unwrap_or(0),
        quota_bytes: v["quotas"]["maxDiskQuota"].as_u64().filter(|q| *q > 0),
        locked: is_locked(&v["permissions"]),
        aliases: alias_addresses(v, domains),
    }
}

fn is_locked(permissions: &Value) -> bool {
    LOCK_PERMISSIONS
        .iter()
        .any(|p| permissions["disabledPermissions"][p] == true)
}

/// One mailbox as a table row: the serialized summary plus typed sort values.
struct AccountRow {
    summary: AccountSummary,
}

/// Zero-sized [`TableSpec`] for the mailbox table; all state lives in the row.
struct AccountSpec;

impl TableSpec for AccountSpec {
    type Row = AccountRow;

    fn columns(&self) -> &'static [&'static str] {
        COLUMNS
    }

    fn value(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        Some(match column {
            "email" => row.summary.email.clone(),
            "description" => row.summary.description.clone().unwrap_or_default(),
            "used_bytes" => row.summary.used_bytes.to_string(),
            // The joined text is the display/search rendering of the alias cell.
            "aliases" => row.summary.aliases.join(", "),
            "domain" => row.summary.domain.clone(),
            "locked" => row.summary.locked.to_string(),
            _ => return None,
        })
    }

    /// Aliases filter and facet one address at a time; an empty list is the absent value.
    fn values(&self, row: &Self::Row, column: &'static str) -> Vec<String> {
        if column == "aliases" {
            return array_cell(&row.summary.aliases);
        }
        vec![self.value(row, column).unwrap_or_default()]
    }

    fn search_text(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        self.value(row, column)
            .map(|value| crate::table_query::fold(&value))
    }

    fn sort_value(&self, row: &Self::Row, column: &'static str) -> SortValue {
        match column {
            // This composite cell displays bytes and quota fill; order by the exact fill ratio.
            "used_bytes" => row
                .summary
                .quota_bytes
                .filter(|quota| *quota > 0)
                .map_or(SortValue::Absent, |quota| {
                    SortValue::Ratio(row.summary.used_bytes, quota)
                }),
            // An array cell sorts on its deterministic minimum address, lowercase.
            "aliases" => array_sort_value(&row.summary.aliases),
            "description" => match &row.summary.description {
                // An absent (or empty) description sorts last in both directions.
                Some(text) if !text.is_empty() => SortValue::Text(text.to_lowercase()),
                _ => SortValue::Absent,
            },
            _ => SortValue::Text(self.value(row, column).unwrap_or_default()),
        }
    }

    fn key(&self, row: &Self::Row) -> String {
        row.summary.id.clone()
    }

    fn default_sort(&self) -> &'static str {
        "email"
    }

    fn default_direction(&self) -> SortDirection {
        SortDirection::Asc
    }
}

fn account_row(v: &Value, domains: &Domains) -> Option<AccountRow> {
    Some(AccountRow {
        summary: summary(v, domains, AccountKind::from_native(v)?),
    })
}

#[utoipa::path(get, path = "/api/v1/accounts", tag = "accounts", operation_id = "accounts_list", params(TableParams),
    responses((status = 200, body = Page<AccountSummary>)))]
pub(crate) async fn list(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<TableParams>,
) -> AppResult<Json<Page<AccountSummary>>> {
    op.require(Capability::ViewDirectory)?;
    let filters = parse_filters(params.filters.as_deref(), COLUMNS)?;
    let q_needle = needle(params.q.as_deref())?;
    let (column, direction) = parse_sort(
        &AccountSpec,
        params.sort_by.as_deref(),
        params.sort_direction,
    )?;
    // Load the whole authorized set once, then apply the shared search and filters here.
    let mut rows: Vec<AccountRow> = load(&state)
        .await?
        .into_iter()
        .filter(|row| table_matches(&AccountSpec, &filters, q_needle.as_deref(), row))
        .collect();
    sort_rows(&AccountSpec, column, direction, &mut rows);
    let page = crate::table_query::TablePage::slice(rows, params.page, params.per_page);
    Ok(Json(Page {
        total: page.total,
        items: page.items.into_iter().map(|r| r.summary).collect(),
    }))
}

/// Distinct values of one mailbox column with their counts.
#[utoipa::path(get, path = "/api/v1/accounts/facets", tag = "accounts", params(FacetQuery),
    responses((status = 200, body = TableFacetPage)))]
pub(crate) async fn account_facets(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<FacetQuery>,
) -> AppResult<Json<TableFacetPage>> {
    op.require(Capability::ViewDirectory)?;
    let column = COLUMNS
        .iter()
        .copied()
        .find(|c| *c == params.column)
        .ok_or_else(|| {
            AppError::invalid("table.query", format!("unknown column {:?}", params.column))
        })?;
    let filters = parse_filters(params.filters.as_deref(), COLUMNS)?;
    let q_needle = needle(params.q.as_deref())?;
    let option_needle = needle(params.search.as_deref())?;
    // The facet sees the unfiltered set: `facet` excludes this column's own filter itself.
    let rows = load(&state).await?;
    let options = search_options(
        facet(&AccountSpec, column, q_needle.as_deref(), &filters, &rows),
        option_needle.as_deref(),
    );
    Ok(Json(facet_page(options, params.page, params.per_page)))
}

/// Read every mailbox; the shared search, filter and facet routines each apply their own rules.
async fn load(state: &AdminState) -> AppResult<Vec<AccountRow>> {
    let domains = state.directory.domains(&state.stalwart).await?;
    Ok(state
        .directory
        .accounts(&state.stalwart)
        .await?
        .iter()
        .filter_map(|v| account_row(v, &domains))
        .collect())
}

/// Read one account with the properties the panel uses.
pub(crate) async fn fetch(state: &AdminState, id: &str) -> AppResult<Value> {
    let got = state
        .stalwart
        .manage(
            "x:Account/get",
            json!({ "ids": [id], "properties": [
                "name", "domainId", "emailAddress", "description", "@type", "usedDiskQuota", "quotas",
                "permissions", "aliases", "createdAt", "credentials",
            ] }),
        )
        .await?;
    let rows = got["list"]
        .as_array()
        .ok_or_else(|| AppError::upstream("malformed native mailbox response"))?;
    let account = match rows.as_slice() {
        [account] if account["id"].as_str() == Some(id) => account,
        [] => return Err(AppError::NotFound("mailbox")),
        _ => {
            return Err(AppError::upstream(
                "native mailbox response did not match the requested id",
            ));
        }
    };
    AccountKind::from_native(account)
        .map(|_| account.clone())
        .ok_or(AppError::NotFound("mailbox"))
}

#[utoipa::path(get, path = "/api/v1/accounts/{id}", tag = "accounts", operation_id = "accounts_details", params(("id" = String, Path)),
    responses((status = 200, body = AccountDetail), (status = 404)))]
pub(crate) async fn details(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<AccountDetail>> {
    op.require(Capability::ViewDirectory)?;
    Ok(Json(detail(&state, &fetch(&state, &id).await?).await?))
}

async fn detail(state: &AdminState, v: &Value) -> AppResult<AccountDetail> {
    let kind = AccountKind::from_native(v).ok_or(AppError::NotFound("mailbox"))?;
    let domains = state.directory.domains(&state.stalwart).await?;
    let mine: BTreeSet<String> = addresses_of(v, &domains).into_iter().collect();
    let lists = state
        .directory
        .lists(&state.stalwart)
        .await?
        .iter()
        .filter(|l| {
            l["recipients"]
                .as_object()
                .is_some_and(|r| r.keys().any(|k| mine.contains(&k.to_lowercase())))
        })
        .map(|l| ListRef {
            id: l["id"].as_str().unwrap_or_default().to_owned(),
            email: l["emailAddress"].as_str().unwrap_or_default().to_owned(),
        })
        .collect();
    let credentials: Vec<&Value> = v["credentials"]
        .as_object()
        .map(|m| m.values().collect())
        .unwrap_or_default();
    Ok(AccountDetail {
        summary: summary(v, &domains, kind),
        created_at: v["createdAt"].as_str().and_then(|s| s.parse().ok()),
        has_password: credentials.iter().any(|c| c["@type"] == "Password"),
        app_credentials: credentials
            .iter()
            .filter(|c| c["@type"] != "Password")
            .count()
            .try_into()
            .unwrap_or(u32::MAX),
        lists,
    })
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct CreateAccount {
    /// Full address of the new mailbox; its domain must exist in Stalwart.
    pub(crate) email: String,
    pub(crate) description: Option<String>,
    /// Disk quota in bytes; absent or 0 means unlimited.
    pub(crate) quota_bytes: Option<u64>,
    /// Initial password; can be set later.
    pub(crate) password: Option<String>,
}

#[utoipa::path(post, path = "/api/v1/accounts", tag = "accounts", operation_id = "accounts_create", request_body = CreateAccount,
    responses((status = 201, body = AccountDetail), (status = 409)))]
pub(crate) async fn create(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Json(req): Json<CreateAccount>,
) -> AppResult<(StatusCode, Json<AccountDetail>)> {
    op.require(Capability::ManageDirectory)?;
    let (name, domain) = split_address(&req.email)?;
    let email = format!("{name}@{domain}");
    let details = json!({ "quota_bytes": req.quota_bytes, "description": req.description, "password_set": req.password.is_some() });
    audit::run(&state.db, &op, "account.create", &email, details, async {
        let domain_id = state.directory.domain_id(&state.stalwart, &domain).await?;
        state.directory.ensure_free(&state.stalwart, &email).await?;
        let mut body = json!({
            "@type": "User",
            "name": name,
            "domainId": domain_id,
            "description": req.description.as_deref().map(str::trim).filter(|d| !d.is_empty()),
            "quotas": quota_map(req.quota_bytes),
        });
        if let Some(pw) = &req.password {
            check_password(pw)?;
            body["credentials"] = json!({ "0": { "@type": "Password", "secret": pw } });
        }
        let created = state
            .stalwart
            .manage_set("Account", json!({ "create": { "new": body } }))
            .await?;
        state.directory.invalidate().await;
        let id = created["created"]["new"]["id"]
            .as_str()
            .ok_or_else(|| AppError::upstream("no id for the created account"))?;
        Ok((
            StatusCode::CREATED,
            Json(detail(&state, &fetch(&state, id).await?).await?),
        ))
    })
    .await
}

fn quota_map(quota: Option<u64>) -> Value {
    match quota.filter(|q| *q > 0) {
        Some(q) => json!({ "maxDiskQuota": q }),
        None => json!({}),
    }
}

fn check_password(pw: &str) -> AppResult<()> {
    if pw.chars().count() < MIN_PASSWORD_LEN {
        return Err(AppError::invalid(
            "validation.password_too_short",
            format!("password must have at least {MIN_PASSWORD_LEN} characters"),
        ));
    }
    Ok(())
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct UpdateAccount {
    /// Empty string removes the description.
    pub(crate) description: Option<String>,
    /// Disk quota in bytes; 0 means unlimited.
    pub(crate) quota_bytes: Option<u64>,
    /// Full set of alias addresses; replaces the current one.
    pub(crate) aliases: Option<Vec<String>>,
}

impl UpdateAccount {
    fn metadata_patch(&self) -> Map<String, Value> {
        let mut patch = Map::new();
        if let Some(description) = &self.description {
            let description = description.trim();
            patch.insert(
                "description".into(),
                if description.is_empty() {
                    Value::Null
                } else {
                    description.into()
                },
            );
        }
        if let Some(quota_bytes) = self.quota_bytes {
            patch.extend(quota_patch(quota_bytes));
        }
        patch
    }
}

#[utoipa::path(patch, path = "/api/v1/accounts/{id}", tag = "accounts", operation_id = "accounts_update", params(("id" = String, Path)),
    request_body = UpdateAccount, responses((status = 200, body = AccountDetail), (status = 409)))]
pub(crate) async fn update(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Json(req): Json<UpdateAccount>,
) -> AppResult<Json<AccountDetail>> {
    op.require(Capability::ManageDirectory)?;
    let current = fetch(&state, &id).await?;
    let domains = state.directory.domains(&state.stalwart).await?;
    let email = current["emailAddress"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let details = json!({
        "description": req.description, "quota_bytes": req.quota_bytes, "aliases": req.aliases,
        "before": { "aliases": alias_addresses(&current, &domains), "quota_bytes": current["quotas"]["maxDiskQuota"] },
    });
    audit::run(&state.db, &op, "account.update", &email, details, async {
        let mut patch = req.metadata_patch();
        if let Some(aliases) = &req.aliases {
            patch.insert(
                "aliases".into(),
                aliases_value(&state, &alias_addresses(&current, &domains), aliases).await?,
            );
        }
        if !patch.is_empty() {
            state
                .stalwart
                .manage_set("Account", json!({ "update": { &id: patch } }))
                .await?;
            state.directory.invalidate().await;
        }
        Ok(Json(detail(&state, &fetch(&state, &id).await?).await?))
    })
    .await
}

/// Alias set to store (`EmailAlias` map); newly added addresses are checked for uniqueness.
/// Shared with mailing lists, which use the same alias shape.
pub(crate) async fn aliases_value(
    state: &AdminState,
    existing: &[String],
    requested: &[String],
) -> AppResult<Value> {
    let mut wanted = BTreeSet::new();
    for address in requested {
        let (name, domain) = split_address(address)?;
        wanted.insert((name, domain));
    }
    let mut out = Map::new();
    for (i, (name, domain)) in wanted.into_iter().enumerate() {
        let address = format!("{name}@{domain}");
        if !existing.contains(&address) {
            state
                .directory
                .ensure_free(&state.stalwart, &address)
                .await?;
        }
        let domain_id = state.directory.domain_id(&state.stalwart, &domain).await?;
        out.insert(
            i.to_string(),
            json!({ "name": name, "domainId": domain_id }),
        );
    }
    Ok(out.into())
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct SetPassword {
    pub(crate) password: String,
}

#[utoipa::path(put, path = "/api/v1/accounts/{id}/password", tag = "accounts", params(("id" = String, Path)),
    request_body = SetPassword, responses((status = 204), (status = 400)))]
pub(crate) async fn set_password(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Json(req): Json<SetPassword>,
) -> AppResult<StatusCode> {
    op.require(Capability::ManageDirectory)?;
    let current = fetch(&state, &id).await?;
    let email = current["emailAddress"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    audit::run(&state.db, &op, "account.password", &email, json!({}), async {
        check_password(&req.password)?;
        // Replace only the primary password; app passwords and API keys stay.
        let credentials = current["credentials"].as_object().cloned().unwrap_or_default();
        let key = credentials
            .iter()
            .find(|(_, c)| c["@type"] == "Password")
            .map_or_else(|| next_key(&credentials), |(k, _)| k.clone());
        let patch = json!({ format!("credentials/{key}"): { "@type": "Password", "secret": req.password } });
        state.stalwart.manage_set("Account", json!({ "update": { &id: patch } })).await?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

fn next_key(map: &Map<String, Value>) -> String {
    // Among len + 1 candidates at least one key is free.
    (0..=map.len())
        .map(|i| i.to_string())
        .find(|k| !map.contains_key(k))
        .expect("a free key exists")
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct SetLock {
    /// true disables sign-in and sending; receiving continues.
    pub(crate) locked: bool,
}

#[utoipa::path(put, path = "/api/v1/accounts/{id}/lock", tag = "accounts", params(("id" = String, Path)),
    request_body = SetLock, responses((status = 200, body = AccountDetail)))]
pub(crate) async fn set_lock(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Json(req): Json<SetLock>,
) -> AppResult<Json<AccountDetail>> {
    op.require(Capability::ManageDirectory)?;
    let current = fetch(&state, &id).await?;
    let email = current["emailAddress"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let action = if req.locked {
        "account.lock"
    } else {
        "account.unlock"
    };
    audit::run(&state.db, &op, action, &email, json!({}), async {
        let patch = lock_patch(&current, req.locked);
        state
            .stalwart
            .manage_set("Account", json!({ "update": { &id: patch } }))
            .await?;
        state.directory.invalidate().await;
        Ok(Json(detail(&state, &fetch(&state, &id).await?).await?))
    })
    .await
}

/// Add or remove the sign-in and sending denial, keeping other explicit permissions.
fn lock_permissions(current: &Value, locked: bool) -> Value {
    let mut enabled = current["enabledPermissions"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut disabled = current["disabledPermissions"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for p in LOCK_PERMISSIONS {
        if locked {
            disabled.insert(p.into(), true.into());
            enabled.remove(p);
        } else {
            disabled.remove(p);
        }
    }
    let kind = current["@type"].as_str().unwrap_or("Inherit");
    if enabled.is_empty() && disabled.is_empty() && kind != "Replace" {
        return json!({ "@type": "Inherit" });
    }
    json!({
        "@type": if kind == "Replace" { "Replace" } else { "Merge" },
        "enabledPermissions": enabled,
        "disabledPermissions": disabled,
    })
}

/// `x:Account/set` patch that flips the lock state and leaves every other field alone.
fn lock_patch(current: &Value, locked: bool) -> Value {
    json!({ "permissions": lock_permissions(&current["permissions"], locked) })
}

/// Change only the disk quota; null removes that limit without clearing other native quotas.
fn quota_patch(quota_bytes: u64) -> Map<String, Value> {
    let value = if quota_bytes == 0 {
        Value::Null
    } else {
        quota_bytes.into()
    };
    [("quotas/maxDiskQuota".into(), value)]
        .into_iter()
        .collect()
}

/// A write applied to every selected mailbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum BulkAction {
    /// Disable or restore sign-in and sending; receiving mail continues.
    Lock { locked: bool },
    /// Disk quota in bytes; 0 means unlimited.
    Quota { quota_bytes: u64 },
}

impl BulkAction {
    /// The `x:Account/set` patch for one mailbox, computed from its current value.
    fn patch(&self, current: &Value) -> Value {
        match self {
            Self::Lock { locked } => lock_patch(current, *locked),
            Self::Quota { quota_bytes } => quota_patch(*quota_bytes).into(),
        }
    }

    fn audit_action(&self) -> &'static str {
        match self {
            Self::Lock { locked: true } => "account.lock",
            Self::Lock { locked: false } => "account.unlock",
            Self::Quota { .. } => "account.quota",
        }
    }

    /// Audit details; `bulk` marks the record as part of a multi-mailbox request.
    fn audit_details(&self) -> Value {
        match self {
            Self::Lock { locked } => json!({ "bulk": true, "locked": locked }),
            Self::Quota { quota_bytes } => json!({ "bulk": true, "quota_bytes": quota_bytes }),
        }
    }
}

/// A write applied to every selected mailbox.
#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct BulkRequest {
    pub(crate) action: BulkAction,
    /// Unique mailbox ids; results come back in this order.
    pub(crate) ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum BulkOutcome {
    Ok,
    Error,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct BulkResult {
    /// The id from the request, so every input can be matched to its outcome.
    pub(crate) id: String,
    /// Address of the mailbox, when it could be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) email: Option<String>,
    pub(crate) outcome: BulkOutcome,
    /// Stable error code (see [`AppError::code`]), never an upstream message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) code: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct BulkResponse {
    pub(crate) succeeded: u64,
    pub(crate) failed: u64,
    pub(crate) results: Vec<BulkResult>,
}

/// Trim the ids and reject the whole request before any write: no ids, a blank id
/// or a repeated id all fail. There is no whole-request count ceiling; callers send
/// bounded packets and the upstream applies native batches.
fn validate_ids(ids: &[String]) -> AppResult<Vec<String>> {
    if ids.is_empty() {
        return Err(AppError::invalid(
            "validation.ids_empty",
            "select at least one mailbox",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(ids.len());
    for raw in ids {
        let id = raw.trim();
        if id.is_empty() {
            return Err(AppError::invalid(
                "validation.id_blank",
                "a mailbox id is blank",
            ));
        }
        if !seen.insert(id.to_owned()) {
            return Err(AppError::invalid(
                "validation.id_duplicate",
                format!("mailbox id {id} is repeated"),
            ));
        }
        out.push(id.to_owned());
    }
    Ok(out)
}

/// Run the action for each id in input order and count the outcomes. A
/// A Stalwart or audit-store outage stops further calls to Stalwart, but the remaining
/// inputs are still reported and audited as errors rather than as success.
async fn run_bulk<F, Fut>(ids: &[String], mut apply: F) -> BulkResponse
where
    F: FnMut(String, Option<&'static str>) -> Fut,
    Fut: Future<Output = AppResult<Option<String>>>,
{
    let mut results = Vec::with_capacity(ids.len());
    let mut succeeded = 0_u64;
    let mut failed = 0_u64;
    let mut outage = None;
    for id in ids {
        match apply(id.clone(), outage).await {
            Ok(email) => {
                succeeded += 1;
                results.push(BulkResult {
                    id: id.clone(),
                    email,
                    outcome: BulkOutcome::Ok,
                    code: None,
                });
            }
            Err(e) => {
                failed += 1;
                let code = e.code();
                if matches!(code, "stalwart.unavailable" | "internal") {
                    outage = Some(code);
                }
                results.push(BulkResult {
                    id: id.clone(),
                    email: None,
                    outcome: BulkOutcome::Error,
                    code: Some(code.to_owned()),
                });
            }
        }
    }
    BulkResponse {
        succeeded,
        failed,
        results,
    }
}

/// Apply the action to one mailbox under its own audit record. A mailbox that cannot be
/// read is audited against the stable request id; a write that runs invalidates the
/// directory cache before the audit row is inserted, so a failed insert cannot leave the
/// cache stale.
async fn apply_target(
    state: &AdminState,
    op: &Operator,
    action: &BulkAction,
    id: &str,
    outage: Option<&'static str>,
) -> AppResult<Option<String>> {
    if let Some(code) = outage {
        let err = if code == "internal" {
            AppError::internal(std::io::Error::other(
                "not attempted after an earlier audit failure",
            ))
        } else {
            AppError::upstream("not attempted after an earlier upstream failure")
        };
        return audit::run(
            &state.db,
            op,
            action.audit_action(),
            id,
            action.audit_details(),
            async { Err::<(), AppError>(err) },
        )
        .await
        .map(|()| None);
    }
    match fetch(state, id).await {
        Ok(current) => {
            let email = current["emailAddress"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            audit::run(
                &state.db,
                op,
                action.audit_action(),
                &email,
                action.audit_details(),
                async {
                    let patch = action.patch(&current);
                    state
                        .stalwart
                        .manage_set("Account", json!({ "update": { id: patch } }))
                        .await?;
                    state.directory.invalidate().await;
                    Ok(())
                },
            )
            .await?;
            Ok(Some(email))
        }
        Err(e) => audit::run(
            &state.db,
            op,
            action.audit_action(),
            id,
            action.audit_details(),
            async { Err::<(), AppError>(e) },
        )
        .await
        .map(|()| None),
    }
}

/// Apply one action to every requested mailbox. The whole request is validated
/// before the first write; every input gets its own result and its own audit row.
#[utoipa::path(post, path = "/api/v1/accounts/bulk", tag = "accounts", request_body = BulkRequest,
    responses((status = 200, body = BulkResponse), (status = 400)))]
pub(crate) async fn bulk(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Json(req): Json<BulkRequest>,
) -> AppResult<Json<BulkResponse>> {
    op.require(Capability::ManageDirectory)?;
    let ids = validate_ids(&req.ids)?;
    let response = run_bulk(&ids, move |id: String, outage: Option<&'static str>| {
        let state = state.clone();
        let op = op.clone();
        let action = req.action.clone();
        async move { apply_target(&state, &op, &action, &id, outage).await }
    })
    .await;
    Ok(Json(response))
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct DeleteQuery {
    /// Full mailbox address, as a confirmation.
    pub(crate) confirm: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Deleted {
    /// Mailing lists the address was removed from.
    pub(crate) removed_from_lists: Vec<String>,
}

#[utoipa::path(delete, path = "/api/v1/accounts/{id}", tag = "accounts", operation_id = "accounts_delete", params(("id" = String, Path), DeleteQuery),
    responses((status = 200, body = Deleted), (status = 400)))]
pub(crate) async fn delete(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> AppResult<Json<Deleted>> {
    op.require(Capability::ManageDirectory)?;
    let current = fetch(&state, &id).await?;
    let email = current["emailAddress"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if !q.confirm.eq_ignore_ascii_case(&email) {
        return Err(AppError::invalid(
            "validation.confirm_mismatch",
            "type the full mailbox address to confirm deletion",
        ));
    }
    let domains = state.directory.domains(&state.stalwart).await?;
    let mine: BTreeSet<String> = addresses_of(&current, &domains).into_iter().collect();
    audit::run(
        &state.db,
        &op,
        "account.delete",
        &email,
        json!({ "addresses": mine }),
        async {
            // Remove the addresses from mailing lists first, so they do not bounce afterwards.
            let mut removed = Vec::new();
            for list in state.directory.lists(&state.stalwart).await? {
                // Remove only this account's addresses by key, so a concurrent
                // membership change to another address is preserved.
                let recipients = list["recipients"].as_object().cloned().unwrap_or_default();
                let mut patch = Map::new();
                for key in recipients.keys() {
                    if mine.contains(&key.to_lowercase()) {
                        patch.insert(recipient_pointer(key), Value::Null);
                    }
                }
                if !patch.is_empty() {
                    let list_id = list["id"].as_str().unwrap_or_default();
                    state
                        .stalwart
                        .manage_set("MailingList", json!({ "update": { list_id: patch } }))
                        .await?;
                    removed.push(list["emailAddress"].as_str().unwrap_or_default().to_owned());
                }
            }
            state
                .stalwart
                .manage_set("Account", json!({ "destroy": [&id] }))
                .await?;
            state.directory.invalidate().await;
            Ok(Json(Deleted {
                removed_from_lists: removed,
            }))
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mailbox row whose description and aliases are exactly what the spec projects.
    fn account_test_row(description: Option<&str>, aliases: &[&str]) -> AccountRow {
        AccountRow {
            summary: AccountSummary {
                id: "acct".into(),
                email: "user@example.org".into(),
                domain: "example.org".into(),
                description: description.map(str::to_owned),
                kind: AccountKind::User,
                used_bytes: 0,
                quota_bytes: None,
                locked: false,
                aliases: aliases.iter().map(|a| (*a).to_owned()).collect(),
            },
        }
    }

    #[test]
    fn quota_usage_sort_orders_exact_percentages_not_absolute_bytes() {
        let row = |name: &str, used, quota| {
            let mut row = account_test_row(None, &[]);
            row.summary.id = name.to_owned();
            row.summary.email = format!("{name}@example.org");
            row.summary.used_bytes = used;
            row.summary.quota_bytes = quota;
            row
        };
        let rows = || {
            vec![
                row("large-low", 900, Some(10_000)),
                row("small-high", 90, Some(100)),
                row("over-quota", 200, Some(100)),
                row("empty", 0, Some(100)),
                row("unlimited", 1, None),
                row("zero-quota", 0, Some(0)),
            ]
        };
        let names = |rows: &[AccountRow]| {
            rows.iter()
                .map(|row| row.summary.id.clone())
                .collect::<Vec<_>>()
        };
        let mut ascending = rows();
        sort_rows(
            &AccountSpec,
            "used_bytes",
            SortDirection::Asc,
            &mut ascending,
        );
        assert_eq!(
            names(&ascending),
            [
                "empty",
                "large-low",
                "small-high",
                "over-quota",
                "unlimited",
                "zero-quota"
            ]
        );
        let mut descending = rows();
        sort_rows(
            &AccountSpec,
            "used_bytes",
            SortDirection::Desc,
            &mut descending,
        );
        assert_eq!(
            names(&descending),
            [
                "over-quota",
                "small-high",
                "large-low",
                "empty",
                "unlimited",
                "zero-quota"
            ]
        );
        let page = crate::table_query::TablePage::slice(descending, 0, 2);
        assert_eq!(names(&page.items), ["over-quota", "small-high"]);
    }

    #[test]
    fn quota_usage_sort_preserves_precision_and_stable_equal_ratio_order() {
        let row = |name: &str, used, quota| {
            let mut row = account_test_row(None, &[]);
            row.summary.id = name.to_owned();
            row.summary.email = format!("{name}@example.org");
            row.summary.used_bytes = used;
            row.summary.quota_bytes = Some(quota);
            row
        };
        let mut rows = vec![
            row("a-higher", u64::MAX - 1, u64::MAX),
            row("z-lower", u64::MAX - 2, u64::MAX),
            row("b-half", 50, 100),
            row("a-half", 5, 10),
        ];
        sort_rows(&AccountSpec, "used_bytes", SortDirection::Asc, &mut rows);
        assert_eq!(
            rows.iter()
                .map(|row| row.summary.id.as_str())
                .collect::<Vec<_>>(),
            ["a-half", "b-half", "z-lower", "a-higher"]
        );
    }

    /// Confirmed class: an absent description projects `Some("")`, so the empty facet option
    /// counts it and the empty filter value selects it, never the `false`/`0` tokens.
    #[test]
    fn empty_description_cell_facets_and_filters_on_empty_not_on_false_or_zero() {
        let rows = vec![
            account_test_row(Some("Team lead"), &[]),
            account_test_row(None, &[]),
        ];
        let options = facet(
            &AccountSpec,
            "description",
            None,
            &parse_filters(None, COLUMNS).unwrap(),
            &rows,
        );
        let empty_count = options
            .iter()
            .find(|o| o.value.is_empty())
            .map_or(0, |o| o.count);
        assert_eq!(empty_count, 1);

        let empty_only = parse_filters(Some(r#"{"description":[""]}"#), COLUMNS).unwrap();
        assert!(table_matches(&AccountSpec, &empty_only, None, &rows[1]));
        assert!(!table_matches(&AccountSpec, &empty_only, None, &rows[0]));
        let zero = parse_filters(Some(r#"{"description":["0"]}"#), COLUMNS).unwrap();
        assert!(
            !table_matches(&AccountSpec, &zero, None, &rows[1]),
            "0 is not the empty cell"
        );
    }

    /// A cleared aliases filter (empty array) is unfiltered, and a non-empty alias filter
    /// matches a single address inside the list by exact equality.
    #[test]
    fn aliases_empty_array_is_unfiltered_and_a_value_matches_one_address() {
        let row = account_test_row(None, &["a@example.org", "b@example.org"]);
        let cleared = parse_filters(Some(r#"{"aliases":[]}"#), COLUMNS).unwrap();
        assert!(
            cleared.by_column().next().is_none(),
            "empty array is cleared"
        );
        assert!(table_matches(&AccountSpec, &cleared, None, &row));

        let one = parse_filters(Some(r#"{"aliases":["b@example.org"]}"#), COLUMNS).unwrap();
        assert!(table_matches(&AccountSpec, &one, None, &row));
        let other = parse_filters(Some(r#"{"aliases":["z@example.org"]}"#), COLUMNS).unwrap();
        assert!(!table_matches(&AccountSpec, &other, None, &row));
    }

    /// The confirmed multi-value class: a facet emits each alias individually, an overlap is not
    /// a substring match, a repeated address counts once, and an empty alias list is selectable.
    #[test]
    fn aliases_facet_individual_addresses_without_substring_or_duplicate_matches() {
        let a = account_test_row(None, &["a@example.org", "b@example.org"]);
        // `an@example.org` contains `a@example.org`? No — exact equality only; add a genuine
        // overlap: `ann@example.org` must NOT be selected by `a@example.org`.
        let overlap = account_test_row(None, &["ann@example.org"]);
        let dup = account_test_row(None, &["dup@example.org", "dup@example.org"]);
        let none = account_test_row(None, &[]);
        let rows = vec![a, overlap, dup, none];

        let options = facet(
            &AccountSpec,
            "aliases",
            None,
            &parse_filters(None, COLUMNS).unwrap(),
            &rows,
        );
        let counts: std::collections::BTreeMap<String, u64> =
            options.into_iter().map(|o| (o.value, o.count)).collect();
        assert_eq!(
            counts.get("a@example.org"),
            Some(&1),
            "one address, one count"
        );
        assert_eq!(counts.get("b@example.org"), Some(&1));
        assert_eq!(counts.get("ann@example.org"), Some(&1));
        assert_eq!(
            counts.get("dup@example.org"),
            Some(&1),
            "deduplicated per row"
        );
        assert_eq!(counts.get(""), Some(&1), "the empty alias cell is offered");

        // Filter by an individual address: exact, so the overlap row is not matched.
        let one = parse_filters(Some(r#"{"aliases":["a@example.org"]}"#), COLUMNS).unwrap();
        assert!(table_matches(&AccountSpec, &one, None, &rows[0]));
        assert!(
            !table_matches(&AccountSpec, &one, None, &rows[1]),
            "no substring"
        );
        assert!(!table_matches(&AccountSpec, &one, None, &rows[3]));

        // The empty alias filter selects the row without aliases.
        let empty = parse_filters(Some(r#"{"aliases":[""]}"#), COLUMNS).unwrap();
        assert!(table_matches(&AccountSpec, &empty, None, &rows[3]));
        assert!(!table_matches(&AccountSpec, &empty, None, &rows[0]));
    }

    #[test]
    fn lock_keeps_other_permissions() {
        let current = json!({ "@type": "Merge", "enabledPermissions": { "impersonate": true }, "disabledPermissions": { "emailReceive": true } });
        let locked = lock_permissions(&current, true);
        assert_eq!(locked["@type"], "Merge");
        assert_eq!(locked["enabledPermissions"], json!({ "impersonate": true }));
        assert_eq!(
            locked["disabledPermissions"],
            json!({ "emailReceive": true, "authenticate": true, "emailSend": true })
        );
        assert!(is_locked(&locked));
        let unlocked = lock_permissions(&locked, false);
        assert_eq!(
            unlocked["disabledPermissions"],
            json!({ "emailReceive": true })
        );
        assert!(!is_locked(&unlocked));
    }

    #[test]
    fn unlock_returns_to_inherit() {
        let locked = lock_permissions(&json!({ "@type": "Inherit" }), true);
        assert_eq!(
            lock_permissions(&locked, false),
            json!({ "@type": "Inherit" })
        );
    }

    #[test]
    fn next_free_credential_key() {
        let map: Map<String, Value> = [("0".to_owned(), json!({})), ("1".to_owned(), json!({}))]
            .into_iter()
            .collect();
        assert_eq!(next_key(&map), "2");
    }

    #[test]
    fn bulk_ids_are_validated_before_any_write() {
        assert_eq!(
            validate_ids(&[" a ".to_owned(), "b".to_owned()]).unwrap(),
            ["a", "b"]
        );
        // There is no whole-request count ceiling: a selection larger than the previous
        // 100-row client cap is accepted, processed in upstream-native batches.
        let many: Vec<String> = (0..1091).map(|i| format!("id{i}")).collect();
        assert_eq!(validate_ids(&many).unwrap().len(), 1091);
        for (ids, code) in [
            (vec![], "validation.ids_empty"),
            (vec![" ".to_owned()], "validation.id_blank"),
            (
                vec!["a".to_owned(), "a".to_owned()],
                "validation.id_duplicate",
            ),
        ] {
            match validate_ids(&ids) {
                Err(AppError::Invalid { code: got, .. }) => assert_eq!(got, code),
                other => panic!("expected {code}, got {other:?}"),
            }
        }
    }

    #[test]
    fn bulk_action_serialization_is_explicitly_tagged() {
        let lock: BulkAction =
            serde_json::from_value(json!({ "type": "lock", "locked": true })).unwrap();
        assert_eq!(lock, BulkAction::Lock { locked: true });
        let quota: BulkAction =
            serde_json::from_value(json!({ "type": "quota", "quota_bytes": 0 })).unwrap();
        assert_eq!(quota, BulkAction::Quota { quota_bytes: 0 });
        assert_eq!(
            serde_json::to_value(&quota).unwrap(),
            json!({ "type": "quota", "quota_bytes": 0 })
        );
        // An unknown action or a missing field is rejected, not silently ignored.
        assert!(serde_json::from_value::<BulkAction>(json!({ "type": "delete" })).is_err());
        assert!(serde_json::from_value::<BulkAction>(json!({ "type": "lock" })).is_err());

        let request: BulkRequest = serde_json::from_value(json!({
            "action": { "type": "lock", "locked": false },
            "ids": ["a", "b"],
        }))
        .unwrap();
        assert_eq!(request.action, BulkAction::Lock { locked: false });
        assert_eq!(request.ids, ["a", "b"]);
    }

    #[test]
    fn bulk_result_shape_omits_absent_optional_fields() {
        let response = BulkResponse {
            succeeded: 1,
            failed: 1,
            results: vec![
                BulkResult {
                    id: "a".to_owned(),
                    email: Some("a@example.com".to_owned()),
                    outcome: BulkOutcome::Ok,
                    code: None,
                },
                BulkResult {
                    id: "missing".to_owned(),
                    email: None,
                    outcome: BulkOutcome::Error,
                    code: Some("not_found".to_owned()),
                },
            ],
        };
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            json!({
                "succeeded": 1,
                "failed": 1,
                "results": [
                    { "id": "a", "email": "a@example.com", "outcome": "ok" },
                    { "id": "missing", "outcome": "error", "code": "not_found" },
                ],
            })
        );
    }

    #[test]
    fn bulk_action_patch_writes_only_the_selected_field() {
        let current = json!({
            "emailAddress": "a@example.com",
            "description": "keep me",
            "permissions": {
                "@type": "Merge",
                "enabledPermissions": { "impersonate": true },
                "disabledPermissions": { "emailReceive": true },
            },
            "quotas": { "maxDiskQuota": 1024, "maxEmails": 113, "maxMailboxes": 19 },
        });

        let lock = BulkAction::Lock { locked: true }.patch(&current);
        assert_eq!(
            lock.as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["permissions"]
        );
        assert_eq!(
            lock["permissions"]["enabledPermissions"],
            json!({ "impersonate": true })
        );
        assert!(is_locked(&lock["permissions"]));

        let quota = BulkAction::Quota { quota_bytes: 2048 }.patch(&current);
        assert_eq!(
            quota
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["quotas/maxDiskQuota"]
        );
        assert_eq!(quota, json!({ "quotas/maxDiskQuota": 2048 }));
        assert_eq!(
            BulkAction::Quota { quota_bytes: 0 }.patch(&current),
            json!({ "quotas/maxDiskQuota": null })
        );
    }

    #[test]
    fn single_and_bulk_quota_updates_only_write_the_native_disk_quota_leaf() {
        // Current and future native quota keys cannot be supplied through this API.
        // Never include a whole quota map, even one reconstructed from a stale read.
        let current = json!({
            "quotas": {
                "maxDiskQuota": 1024,
                "maxEmails": 113,
                "maxMailboxes": 19,
                "maxSieveScripts": 8,
                "maxCalendars": 7,
            },
        });
        for quota_bytes in [0, 1, 2048, u64::MAX] {
            let request: UpdateAccount =
                serde_json::from_value(json!({ "quota_bytes": quota_bytes })).unwrap();
            let single = Value::Object(request.metadata_patch());
            let bulk = BulkAction::Quota { quota_bytes }.patch(&current);
            let expected = json!({
                "quotas/maxDiskQuota": (quota_bytes > 0).then_some(quota_bytes),
            });
            assert_eq!(single, expected);
            assert_eq!(bulk, expected);
        }
    }

    #[test]
    fn account_metadata_patch_distinguishes_omission_from_explicit_clear() {
        for (body, expected) in [
            (json!({}), json!({})),
            (json!({ "quota_bytes": null }), json!({})),
            (
                json!({ "description": "  keep me  " }),
                json!({ "description": "keep me" }),
            ),
            (
                json!({ "description": "  ", "quota_bytes": 0 }),
                json!({ "description": null, "quotas/maxDiskQuota": null }),
            ),
        ] {
            let request: UpdateAccount = serde_json::from_value(body).unwrap();
            assert_eq!(Value::Object(request.metadata_patch()), expected);
        }
    }

    #[tokio::test]
    async fn bulk_applies_every_requested_id_in_order() {
        let ids = vec!["a".to_owned(), "b".to_owned()];
        let mut touched = Vec::new();
        let response = run_bulk(&ids, |id, _outage| {
            touched.push(id.clone());
            let email = format!("{id}@example.com");
            async move { Ok(Some(email)) }
        })
        .await;
        assert_eq!(touched, ["a", "b"]);
        assert_eq!(response.succeeded, 2);
        assert_eq!(response.failed, 0);
        assert_eq!(
            response
                .results
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert!(
            response
                .results
                .iter()
                .all(|r| r.outcome == BulkOutcome::Ok && r.code.is_none())
        );
    }

    #[tokio::test]
    async fn bulk_covers_a_selection_beyond_the_old_row_cap_without_truncation() {
        // 1091 explicit targets: every one is reported in input order, mixed outcomes are
        // preserved per target, and nothing is silently dropped.
        let ids: Vec<String> = (0..1091).map(|i| format!("id{i}")).collect();
        let mut seen: Vec<String> = Vec::new();
        let response = run_bulk(&ids, |id, _outage| {
            seen.push(id.clone());
            let failed = id.ends_with('0');
            async move {
                if failed {
                    Err(AppError::NotFound("mailbox is gone"))
                } else {
                    Ok(Some(format!("{id}@example.com")))
                }
            }
        })
        .await;
        assert_eq!(seen.len(), 1091);
        assert_eq!(seen, ids, "every target is attempted once, in order");
        assert_eq!(response.results.len(), 1091, "no result is truncated");
        assert_eq!(
            response
                .results
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ids.iter().map(String::as_str).collect::<Vec<_>>()
        );
        assert_eq!(response.succeeded + response.failed, 1091);
        for result in &response.results {
            if result.id.ends_with('0') {
                assert_eq!(result.outcome, BulkOutcome::Error);
                assert!(result.code.is_some());
            } else {
                assert_eq!(result.outcome, BulkOutcome::Ok);
            }
        }
    }

    #[tokio::test]
    async fn bulk_outage_gate_reports_every_later_target_and_never_retries() {
        // After the first upstream failure every later target still gets a result,
        // is audited as an error, and is never retried against Stalwart.
        let ids: Vec<String> = (0..150).map(|i| format!("id{i}")).collect();
        let mut attempted: Vec<String> = Vec::new();
        let response = run_bulk(&ids, |id, outage| {
            if outage.is_none() {
                attempted.push(id.clone());
            }
            let first = id == "id0";
            async move {
                if first {
                    Err(AppError::upstream("Stalwart is unavailable"))
                } else if outage.is_some() {
                    Err(AppError::upstream("not attempted"))
                } else {
                    Ok(Some(format!("{id}@example.com")))
                }
            }
        })
        .await;
        assert_eq!(
            attempted,
            ["id0"],
            "the outage stops further Stalwart calls"
        );
        assert_eq!(response.results.len(), 150, "no later target is dropped");
        assert_eq!(response.failed, 150);
        assert!(
            response
                .results
                .iter()
                .all(|r| r.code.as_deref() == Some("stalwart.unavailable"))
        );
    }

    #[tokio::test]
    async fn bulk_reports_errors_and_never_fakes_success_during_an_outage() {
        let ids = vec!["ok".to_owned(), "down".to_owned(), "after".to_owned()];
        let mut calls = 0_u32;
        let response = run_bulk(&ids, |id, outage| {
            calls += 1;
            async move {
                match id.as_str() {
                    "ok" => Ok(Some("ok@example.com".to_owned())),
                    "down" => Err(AppError::upstream("Stalwart is unavailable")),
                    _ => {
                        assert!(outage.is_some(), "later targets must see the outage");
                        Err(AppError::upstream("not attempted"))
                    }
                }
            }
        })
        .await;
        assert_eq!(calls, 3);
        assert_eq!(response.succeeded, 1);
        assert_eq!(response.failed, 2);
        assert_eq!(response.results[0].outcome, BulkOutcome::Ok);
        assert_eq!(
            response.results[1].code.as_deref(),
            Some("stalwart.unavailable")
        );
        assert_eq!(response.results[2].outcome, BulkOutcome::Error);
        assert_eq!(
            response.results[2].code.as_deref(),
            Some("stalwart.unavailable")
        );
    }

    #[tokio::test]
    async fn bulk_stops_writes_after_audit_store_failure() {
        let ids = vec!["down".to_owned(), "after".to_owned()];
        let mut writes = 0;
        let response = run_bulk(&ids, |id, outage| {
            if outage.is_none() {
                writes += 1;
            }
            async move {
                if id == "down" {
                    Err(AppError::internal(std::io::Error::other(
                        "audit store unavailable",
                    )))
                } else {
                    assert_eq!(outage, Some("internal"));
                    Err(AppError::internal(std::io::Error::other("not attempted")))
                }
            }
        })
        .await;
        assert_eq!(writes, 1, "do not mutate further mailboxes without audit");
        assert_eq!(response.succeeded, 0);
        assert_eq!(response.failed, 2);
        assert!(
            response
                .results
                .iter()
                .all(|result| result.code.as_deref() == Some("internal"))
        );
    }

    #[test]
    fn bulk_route_does_not_conflict_with_the_id_route() {
        // Building the router panics on a duplicate path; `/accounts/bulk` must coexist
        // with the `/accounts/{id}` parameter route.
        let _router = router();
    }
}
