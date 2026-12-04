//! Native directory accounts: Stalwart `x:Account` Group and Resource objects.
//!
//! Wire names follow Stalwart 1.2.3, where `Account` is a tagged enum of
//! `User`, `Group` and `Resource`. A group carries only metadata; membership is the
//! `memberGroupIds` set on member user accounts. Resources add `kind`, `capacity`,
//! `location`, `booking` and `delegateIds`.
//!
//! Group membership writes change one link on an existing user account. Native roles and OAuth
//! clients live in the `roles` and `oauth` submodules; they never request or return stored
//! secrets. Mailboxes and mailing lists keep their own routes.

use std::{collections::BTreeSet, sync::Arc};

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, patch};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::{IntoParams, OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, Operator};
use crate::directory::{ACCOUNT_PROPERTIES, Domains, RESOURCE_PROPERTIES, split_address};
use crate::error::{AppError, AppResult};
use crate::page::Page;
use crate::server::operations::native_id;
use crate::table_query::{
    FacetQuery, SortDirection, SortValue, TableFacetOption, TableFacetPage, TableParams, TableSpec,
    array_cell, array_sort_value, facet, facet_page, matches as table_matches, needle,
    parse_filters, parse_sort, search_options, sort_rows,
};

mod oauth;
mod roles;

/// Serialize Starmin's directory writes. Stalwart applies a patch against the object it
/// reads at write time and reconciles resource delegates after the write, so two
/// concurrent edits from Starmin could otherwise both pass their preconditions and
/// interleave alias slots or delegate ACL snapshots. The native WebUI is retired;
/// break-glass native API writes remain outside this lock and are not a supported editor.
static DIRECTORY_WRITES: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

const GROUP_TYPE: &str = "Group";
const USER_TYPE: &str = "User";
const RESOURCE_TYPE: &str = "Resource";
const GROUP_PROPERTIES: &[&str] = &[
    "name",
    "domainId",
    "emailAddress",
    "description",
    "@type",
    "aliases",
    "createdAt",
];
const GROUP_COLUMNS: &[&str] = &["email", "description", "domain", "members", "aliases"];
const RESOURCE_COLUMNS: &[&str] = &[
    "email",
    "description",
    "domain",
    "kind",
    "capacity",
    "location",
    "booking",
    "aliases",
];
const MAX_DESCRIPTION: usize = 4096;
const MAX_LOCATION: usize = 255;

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/native/groups", get(list_groups).post(create_group))
        .route("/native/groups/facets", get(group_facets))
        .route(
            "/native/groups/{id}",
            get(group_details).patch(update_group).delete(delete_group),
        )
        .route("/native/groups/{id}/members", patch(update_group_member))
        .route(
            "/native/resources",
            get(list_resources).post(create_resource),
        )
        .route("/native/resources/facets", get(resource_facets))
        .route(
            "/native/resources/{id}",
            get(resource_details)
                .patch(update_resource)
                .delete(delete_resource),
        )
        .merge(roles::router())
        .merge(oauth::router())
}

#[derive(OpenApi)]
#[openapi(
    paths(
        list_groups,
        group_facets,
        group_details,
        create_group,
        update_group,
        update_group_member,
        delete_group,
        list_resources,
        resource_facets,
        resource_details,
        create_resource,
        update_resource,
        delete_resource,
    ),
    components(schemas(
        Page<GroupSummary>,
        Page<ResourceSummary>,
        TableFacetPage,
        TableFacetOption,
        GroupSummary,
        GroupDetail,
        ResourceSummary,
        ResourceDetail,
        ResourceKind,
        BookingMode,
        CreateGroup,
        UpdateGroup,
        UpdateGroupMember,
        CreateResource,
        UpdateResource,
    ))
)]
pub(crate) struct Api;

/// Merge the account, role and OAuth sections that share this route module.
pub(crate) fn openapi() -> utoipa::openapi::OpenApi {
    let mut doc = Api::openapi();
    doc.merge(roles::Api::openapi());
    doc.merge(oauth::Api::openapi());
    doc
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct GroupSummary {
    pub(crate) id: String,
    pub(crate) email: String,
    pub(crate) domain: String,
    pub(crate) description: Option<String>,
    pub(crate) aliases: Vec<String>,
    /// User accounts whose `memberGroupIds` contains this group.
    pub(crate) member_count: u32,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct GroupDetail {
    #[serde(flatten)]
    pub(crate) summary: GroupSummary,
    pub(crate) created_at: Option<DateTime<Utc>>,
    pub(crate) members: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ResourceKind {
    Room,
    Equipment,
}

impl ResourceKind {
    fn native(self) -> &'static str {
        match self {
            Self::Room => "room",
            Self::Equipment => "equipment",
        }
    }

    fn parse(value: &str) -> AppResult<Self> {
        match value {
            "room" => Ok(Self::Room),
            "equipment" => Ok(Self::Equipment),
            _ => Err(AppError::upstream("native resource has an unknown kind")),
        }
    }

    fn api_name(self) -> &'static str {
        match self {
            Self::Room => "room",
            Self::Equipment => "equipment",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum BookingMode {
    #[default]
    Manual,
    Automatic,
}

impl BookingMode {
    fn parse(value: &str) -> AppResult<Self> {
        match value {
            "Manual" => Ok(Self::Manual),
            "Automatic" => Ok(Self::Automatic),
            _ => Err(AppError::upstream(
                "native resource has an unknown booking mode",
            )),
        }
    }

    fn api_name(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Automatic => "automatic",
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ResourceSummary {
    pub(crate) id: String,
    pub(crate) email: String,
    pub(crate) domain: String,
    pub(crate) description: Option<String>,
    pub(crate) aliases: Vec<String>,
    /// Users allowed to manage the resource calendar.
    pub(crate) delegates: Vec<String>,
    pub(crate) kind: ResourceKind,
    pub(crate) capacity: Option<u64>,
    pub(crate) location: Option<String>,
    pub(crate) booking: BookingMode,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ResourceDetail {
    #[serde(flatten)]
    pub(crate) summary: ResourceSummary,
    pub(crate) created_at: Option<DateTime<Utc>>,
}

struct Common {
    id: String,
    email: String,
    domain: String,
    description: Option<String>,
    aliases: Vec<String>,
}

fn required_str<'a>(value: &'a Value, key: &str) -> AppResult<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::upstream(format!("native account has no string {key}")))
}

fn optional_str(value: &Value, key: &str) -> AppResult<Option<String>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(AppError::upstream(format!(
            "native account has an invalid {key}"
        ))),
    }
}

fn optional_u64(value: &Value, key: &str) -> AppResult<Option<u64>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => number
            .as_u64()
            .map(Some)
            .ok_or_else(|| AppError::upstream(format!("native account has an invalid {key}"))),
        Some(_) => Err(AppError::upstream(format!(
            "native account has an invalid {key}"
        ))),
    }
}

fn optional_date(value: &Value, key: &str) -> AppResult<Option<DateTime<Utc>>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => text
            .parse()
            .map(Some)
            .map_err(|_| AppError::upstream(format!("native account has an invalid {key}"))),
        Some(_) => Err(AppError::upstream(format!(
            "native account has an invalid {key}"
        ))),
    }
}

fn strict_aliases(value: &Value, domains: &Domains) -> AppResult<Vec<String>> {
    let Some(aliases) = value.get("aliases") else {
        return Ok(Vec::new());
    };
    let aliases = aliases
        .as_object()
        .ok_or_else(|| AppError::upstream("native account aliases are not an object"))?;
    let mut out = Vec::with_capacity(aliases.len());
    for alias in aliases.values() {
        let name = required_str(alias, "name")?;
        let domain_id = required_str(alias, "domainId")?;
        let domain = domains
            .get(domain_id)
            .ok_or_else(|| AppError::upstream("native alias references an unknown domain"))?;
        out.push(format!("{}@{domain}", name.to_lowercase()));
    }
    out.sort();
    Ok(out)
}

fn common(value: &Value, domains: &Domains) -> AppResult<Common> {
    let id = required_str(value, "id")?;
    if id.is_empty() {
        return Err(AppError::upstream("native account has an empty id"));
    }
    let name = required_str(value, "name")?;
    let domain_id = required_str(value, "domainId")?;
    let domain = domains
        .get(domain_id)
        .ok_or_else(|| AppError::upstream("native account references an unknown domain"))?
        .clone();
    let email = required_str(value, "emailAddress")?;
    if !email.eq_ignore_ascii_case(&format!("{name}@{domain}")) {
        return Err(AppError::upstream(
            "native account address does not match its name and domain",
        ));
    }
    Ok(Common {
        id: id.to_owned(),
        email: email.to_owned(),
        domain,
        description: optional_str(value, "description")?,
        aliases: strict_aliases(value, domains)?,
    })
}

fn member_group_map(user: &Value) -> AppResult<Option<&Map<String, Value>>> {
    user.get("memberGroupIds")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_object()
                .ok_or_else(|| AppError::upstream("native user memberGroupIds is not an object"))
        })
        .transpose()
}

fn group_members(accounts: &[Value], group_id: &str) -> AppResult<Vec<String>> {
    let mut members = Vec::new();
    for account in accounts.iter().filter(|row| row["@type"] == USER_TYPE) {
        if let Some(enabled) = member_group_map(account)?.and_then(|groups| groups.get(group_id)) {
            if enabled != &Value::Bool(true) {
                return Err(AppError::upstream(
                    "native user memberGroupIds has a non-boolean member",
                ));
            }
            members.push(required_str(account, "emailAddress")?.to_lowercase());
        }
    }
    members.sort();
    Ok(members)
}

fn project_group(value: &Value, domains: &Domains, accounts: &[Value]) -> AppResult<GroupDetail> {
    if required_str(value, "@type")? != GROUP_TYPE {
        return Err(AppError::upstream("native account is not a group"));
    }
    let common = common(value, domains)?;
    let members = group_members(accounts, &common.id)?;
    let member_count = u32::try_from(members.len()).unwrap_or(u32::MAX);
    Ok(GroupDetail {
        summary: GroupSummary {
            id: common.id,
            email: common.email,
            domain: common.domain,
            description: common.description,
            aliases: common.aliases,
            member_count,
        },
        created_at: optional_date(value, "createdAt")?,
        members,
    })
}

fn booking_mode(value: &Value) -> AppResult<BookingMode> {
    let booking = value
        .get("booking")
        .ok_or_else(|| AppError::upstream("native resource has no booking"))?;
    let mode = BookingMode::parse(required_str(booking, "@type")?)?;
    if mode == BookingMode::Automatic {
        for key in ["allowConflicts", "allowRecurring", "allowExternal"] {
            booking.get(key).and_then(Value::as_bool).ok_or_else(|| {
                AppError::upstream(format!("native resource booking has no {key}"))
            })?;
        }
        for key in ["bookingWindow", "maxDuration"] {
            if let Some(window) = booking.get(key)
                && !window.is_null()
                && window.as_u64().is_none()
            {
                return Err(AppError::upstream(format!(
                    "native resource booking has an invalid {key}"
                )));
            }
        }
    }
    Ok(mode)
}

fn alias_objects(
    value: &Value,
    domains: &Domains,
) -> AppResult<std::collections::BTreeMap<String, (String, Value)>> {
    let Some(aliases) = value.get("aliases").filter(|value| !value.is_null()) else {
        return Ok(std::collections::BTreeMap::new());
    };
    let aliases = aliases
        .as_object()
        .ok_or_else(|| AppError::upstream("native aliases is not an object"))?;
    let mut out = std::collections::BTreeMap::new();
    for (key, alias) in aliases {
        let name = required_str(alias, "name")?;
        let domain = domains
            .get(required_str(alias, "domainId")?)
            .ok_or_else(|| AppError::upstream("native alias references an unknown domain"))?;
        out.insert(
            format!("{name}@{domain}").to_lowercase(),
            (key.clone(), alias.clone()),
        );
    }
    Ok(out)
}

fn normalized_addresses(addresses: &[String]) -> BTreeSet<String> {
    addresses
        .iter()
        .map(|address| address.trim().to_lowercase())
        .filter(|address| !address.is_empty())
        .collect()
}

async fn alias_patch(
    state: &AdminState,
    current: &Value,
    requested: &[String],
    domains: &Domains,
) -> AppResult<Map<String, Value>> {
    let existing = alias_objects(current, domains)?;
    let wanted = normalized_addresses(requested);
    let mut patch = Map::new();
    for (address, (key, _)) in &existing {
        if !wanted.contains(address) {
            patch.insert(format!("aliases/{key}"), Value::Null);
        }
    }
    let mut next = existing
        .values()
        .filter_map(|(key, _)| key.parse::<u64>().ok())
        .max()
        .map_or(0, |index| index + 1);
    for address in wanted {
        if existing.contains_key(&address) {
            continue;
        }
        let (name, domain) = split_address(&address)?;
        state
            .directory
            .ensure_free(&state.stalwart, &address)
            .await?;
        patch.insert(
            format!("aliases/{next}"),
            json!({
                "name": name,
                "domainId": state.directory.domain_id(&state.stalwart, &domain).await?,
            }),
        );
        next += 1;
    }
    Ok(patch)
}

fn current_delegate_ids(value: &Value) -> AppResult<BTreeSet<String>> {
    let Some(delegates) = value.get("delegateIds").filter(|value| !value.is_null()) else {
        return Ok(BTreeSet::new());
    };
    let delegates = delegates
        .as_object()
        .ok_or_else(|| AppError::upstream("native resource delegateIds is not an object"))?;
    delegates
        .iter()
        .map(|(id, enabled)| {
            if enabled == &Value::Bool(true) && native_id(id) {
                Ok(id.clone())
            } else {
                Err(AppError::upstream(
                    "native resource has an invalid delegate",
                ))
            }
        })
        .collect()
}

fn delegate_patch(current: &BTreeSet<String>, requested: &BTreeSet<String>) -> Map<String, Value> {
    let mut patch = Map::new();
    for id in current.difference(requested) {
        patch.insert(format!("delegateIds/{id}"), Value::Bool(false));
    }
    for id in requested.difference(current) {
        patch.insert(format!("delegateIds/{id}"), Value::Bool(true));
    }
    patch
}

fn delegate_addresses(value: &Value, accounts: &[Value]) -> AppResult<Vec<String>> {
    let Some(delegates) = value.get("delegateIds").filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let delegates = delegates
        .as_object()
        .ok_or_else(|| AppError::upstream("native resource delegateIds is not an object"))?;
    let mut addresses = Vec::new();
    for (id, enabled) in delegates {
        if enabled != &Value::Bool(true) {
            return Err(AppError::upstream(
                "native resource has a non-boolean delegate",
            ));
        }
        let Some(account) = accounts
            .iter()
            .find(|row| row["id"].as_str() == Some(id) && row["@type"].as_str() == Some(USER_TYPE))
        else {
            // A stale native delegate can survive a deleted account until the
            // native cleanup runs. Keep the resource visible; the next successful
            // directory read will resolve or drop the row.
            continue;
        };
        addresses.push(required_str(account, "emailAddress")?.to_lowercase());
    }
    addresses.sort();
    addresses.dedup();
    Ok(addresses)
}

fn project_resource(
    value: &Value,
    domains: &Domains,
    accounts: &[Value],
) -> AppResult<ResourceDetail> {
    if required_str(value, "@type")? != RESOURCE_TYPE {
        return Err(AppError::upstream("native account is not a resource"));
    }
    let common = common(value, domains)?;
    Ok(ResourceDetail {
        summary: ResourceSummary {
            id: common.id,
            email: common.email,
            domain: common.domain,
            description: common.description,
            aliases: common.aliases,
            delegates: delegate_addresses(value, accounts)?,
            kind: ResourceKind::parse(required_str(value, "kind")?)?,
            capacity: optional_u64(value, "capacity")?,
            location: optional_str(value, "location")?,
            booking: booking_mode(value)?,
        },
        created_at: optional_date(value, "createdAt")?,
    })
}

/// One group as a table row: the projected summary plus typed sort values.
struct GroupRow {
    summary: GroupSummary,
}

struct GroupSpec;

impl TableSpec for GroupSpec {
    type Row = GroupRow;

    fn columns(&self) -> &'static [&'static str] {
        GROUP_COLUMNS
    }

    fn value(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        Some(match column {
            "email" => row.summary.email.clone(),
            "description" => row.summary.description.clone().unwrap_or_default(),
            "domain" => row.summary.domain.clone(),
            "members" => row.summary.member_count.to_string(),
            "aliases" => row.summary.aliases.join(", "),
            _ => return None,
        })
    }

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
            "members" => SortValue::Number(u64::from(row.summary.member_count)),
            "aliases" => array_sort_value(&row.summary.aliases),
            "description" => match &row.summary.description {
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

/// One resource as a table row.
struct ResourceRow {
    summary: ResourceSummary,
}

struct ResourceSpec;

impl TableSpec for ResourceSpec {
    type Row = ResourceRow;

    fn columns(&self) -> &'static [&'static str] {
        RESOURCE_COLUMNS
    }

    fn value(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        Some(match column {
            "email" => row.summary.email.clone(),
            "description" => row.summary.description.clone().unwrap_or_default(),
            "domain" => row.summary.domain.clone(),
            "kind" => row.summary.kind.api_name().to_owned(),
            "capacity" => row
                .summary
                .capacity
                .map_or_else(String::new, |value| value.to_string()),
            "location" => row.summary.location.clone().unwrap_or_default(),
            "booking" => row.summary.booking.api_name().to_owned(),
            "aliases" => row.summary.aliases.join(", "),
            _ => return None,
        })
    }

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
            "capacity" => row
                .summary
                .capacity
                .map_or(SortValue::Absent, SortValue::Number),
            "aliases" => array_sort_value(&row.summary.aliases),
            "description" => match &row.summary.description {
                Some(text) if !text.is_empty() => SortValue::Text(text.to_lowercase()),
                _ => SortValue::Absent,
            },
            "location" => match &row.summary.location {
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

fn require_view(op: &Operator) -> AppResult<()> {
    op.require(Capability::ViewDirectory)
}

fn require_manage(op: &Operator) -> AppResult<()> {
    op.require(Capability::ManageDirectory)
}

fn require_membership_write(op: &Operator) -> AppResult<()> {
    require_manage(op)?;
    op.require(Capability::ReadMail)
}

async fn load_groups(state: &AdminState) -> AppResult<Vec<GroupRow>> {
    let domains = state.directory.domains(&state.stalwart).await?;
    let accounts = state.directory.accounts(&state.stalwart).await?;
    let mut rows = Vec::new();
    for value in accounts
        .iter()
        .filter(|value| value.get("@type").and_then(Value::as_str) == Some("Group"))
    {
        rows.push(GroupRow {
            summary: project_group(value, &domains, &accounts)?.summary,
        });
    }
    Ok(rows)
}

async fn accounts_for_resources(state: &AdminState, resources: &[Value]) -> AppResult<Vec<Value>> {
    let mut accounts = state.directory.accounts(&state.stalwart).await?;
    let known: BTreeSet<String> = accounts
        .iter()
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect();
    let missing: BTreeSet<String> = resources
        .iter()
        .map(current_delegate_ids)
        .collect::<AppResult<Vec<_>>>()?
        .into_iter()
        .flatten()
        .filter(|id| !known.contains(id))
        .collect();
    let missing: Vec<_> = missing.into_iter().collect();
    for chunk in missing.chunks(500) {
        let got = state
            .stalwart
            .manage_bounded(
                "x:Account/get",
                json!({ "ids": chunk, "properties": ACCOUNT_PROPERTIES }),
            )
            .await?;
        let list = got["list"]
            .as_array()
            .ok_or_else(|| AppError::upstream("native delegate read has no list"))?;
        accounts.extend(list.iter().cloned());
    }
    Ok(accounts)
}

async fn load_resources(state: &AdminState) -> AppResult<Vec<ResourceRow>> {
    let domains = state.directory.domains(&state.stalwart).await?;
    let resources = state.directory.resources(&state.stalwart).await?;
    let accounts = accounts_for_resources(state, &resources).await?;
    let mut rows = Vec::new();
    for value in &resources {
        rows.push(ResourceRow {
            summary: project_resource(value, &domains, &accounts)?.summary,
        });
    }
    Ok(rows)
}

fn page_rows<S: TableSpec>(
    spec: &S,
    mut rows: Vec<S::Row>,
    params: &TableParams,
) -> AppResult<(u64, Vec<S::Row>)> {
    let filters = parse_filters(params.filters.as_deref(), spec.columns())?;
    let q_needle = needle(params.q.as_deref())?;
    let (column, direction) = parse_sort(spec, params.sort_by.as_deref(), params.sort_direction)?;
    rows.retain(|row| table_matches(spec, &filters, q_needle.as_deref(), row));
    sort_rows(spec, column, direction, &mut rows);
    let page = crate::table_query::TablePage::slice(rows, params.page, params.per_page);
    Ok((page.total, page.items))
}

fn facet_result<S: TableSpec>(
    spec: &S,
    rows: &[S::Row],
    params: &FacetQuery,
) -> AppResult<TableFacetPage> {
    let column = spec
        .columns()
        .iter()
        .copied()
        .find(|column| *column == params.column)
        .ok_or_else(|| {
            AppError::invalid("table.query", format!("unknown column {:?}", params.column))
        })?;
    let filters = parse_filters(params.filters.as_deref(), spec.columns())?;
    let q_needle = needle(params.q.as_deref())?;
    let option_needle = needle(params.search.as_deref())?;
    let options = search_options(
        facet(spec, column, q_needle.as_deref(), &filters, rows),
        option_needle.as_deref(),
    );
    Ok(facet_page(options, params.page, params.per_page))
}

/// The native object must be the row that was requested and the type this route owns.
///
/// Stalwart answers `x:<Object>/get` with the objects it found; a stale or malformed reply
/// must never let a scoped route read, update or destroy another object or kind.
fn guard_object<'a>(
    value: &'a Value,
    id: &str,
    expected_type: Option<&str>,
) -> AppResult<&'a Value> {
    if id.is_empty() {
        return Err(AppError::invalid(
            "native_directory.invalid_id",
            "an object id is required",
        ));
    }
    let actual_id = required_str(value, "id")?;
    if actual_id != id {
        return Err(AppError::upstream(
            "native object id does not match the requested object",
        ));
    }
    match (expected_type, value.get("@type")) {
        (Some(expected), Some(Value::String(actual))) if actual == expected => {}
        (Some(_), _) => {
            return Err(AppError::upstream(
                "native object type does not match the requested scope",
            ));
        }
        // Role and OAuthClient objects have no `@type` on the v1.2.3 wire; the typed
        // `x:<Object>/get` method is the type proof. An unexpected discriminator is rejected.
        (None, None) => {}
        (None, Some(_)) => {
            return Err(AppError::upstream(
                "native object returned an unexpected type discriminator",
            ));
        }
    }
    Ok(value)
}

async fn fetch_scoped_object(
    stalwart: &crate::stalwart::Stalwart,
    object: &str,
    id: &str,
    expected_type: Option<&str>,
    properties: &[&str],
) -> AppResult<Value> {
    let got = stalwart
        .manage(
            &format!("x:{object}/get"),
            json!({ "ids": [id], "properties": properties }),
        )
        .await?;
    let list = got["list"]
        .as_array()
        .ok_or_else(|| AppError::upstream("native scoped response has no list"))?;
    match list.as_slice() {
        [value] => guard_object(value, id, expected_type).cloned(),
        [] => Err(AppError::NotFound("native directory object")),
        _ => Err(AppError::upstream("unexpected native scoped response")),
    }
}

async fn fetch_scoped_account(
    stalwart: &crate::stalwart::Stalwart,
    id: &str,
    expected_type: &str,
    properties: &[&str],
) -> AppResult<Value> {
    fetch_scoped_object(stalwart, "Account", id, Some(expected_type), properties).await
}

async fn create_account(stalwart: &crate::stalwart::Stalwart, body: Value) -> AppResult<String> {
    let created = stalwart
        .manage_set("Account", json!({ "create": { "new": body } }))
        .await?;
    created["created"]["new"]["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| AppError::upstream("no id for the created native account"))
}

/// Re-check identity and type immediately before a scoped update.
async fn update_scoped_object(
    stalwart: &crate::stalwart::Stalwart,
    object: &str,
    id: &str,
    expected_type: Option<&str>,
    patch: Value,
) -> AppResult<()> {
    fetch_scoped_object(stalwart, object, id, expected_type, &["id", "@type"]).await?;
    stalwart
        .manage_set(object, json!({ "update": { (id): patch } }))
        .await?;
    Ok(())
}

/// Re-check identity and type immediately before a scoped destroy.
async fn destroy_scoped_object(
    stalwart: &crate::stalwart::Stalwart,
    object: &str,
    id: &str,
    expected_type: Option<&str>,
) -> AppResult<()> {
    fetch_scoped_object(stalwart, object, id, expected_type, &["id", "@type"]).await?;
    stalwart
        .manage_set(object, json!({ "destroy": [id] }))
        .await?;
    Ok(())
}

async fn update_scoped_account(
    stalwart: &crate::stalwart::Stalwart,
    id: &str,
    expected_type: &str,
    patch: Value,
) -> AppResult<()> {
    update_scoped_object(stalwart, "Account", id, Some(expected_type), patch).await
}

async fn destroy_scoped_account(
    stalwart: &crate::stalwart::Stalwart,
    id: &str,
    expected_type: &str,
) -> AppResult<()> {
    destroy_scoped_object(stalwart, "Account", id, Some(expected_type)).await
}

fn booking_value(mode: BookingMode) -> Value {
    match mode {
        BookingMode::Manual => json!({ "@type": "Manual" }),
        // The panel exposes only the mode; hidden automatic options take native defaults.
        BookingMode::Automatic => json!({
            "@type": "Automatic",
            "allowConflicts": false,
            "allowRecurring": false,
            "allowExternal": false,
        }),
    }
}

fn group_create_body(name: &str, domain_id: &str, description: Option<&str>) -> Value {
    json!({
        "@type": "Group",
        "name": name,
        "domainId": domain_id,
        "description": description,
    })
}

fn resource_create_body(
    name: &str,
    domain_id: &str,
    description: Option<&str>,
    kind: ResourceKind,
    capacity: Option<u64>,
    location: Option<&str>,
    booking: BookingMode,
) -> Value {
    json!({
        "@type": "Resource",
        "name": name,
        "domainId": domain_id,
        "description": description,
        "kind": kind.native(),
        "capacity": capacity,
        "location": location,
        "booking": booking_value(booking),
    })
}

#[expect(
    clippy::option_option,
    reason = "Outer absence means unchanged; inner None clears the native value."
)]
fn group_update_body(
    description: Option<Option<&str>>,
    alias_patch: Option<&Map<String, Value>>,
) -> Value {
    let mut patch = Map::new();
    if let Some(description) = description {
        patch.insert("description".into(), json!(description));
    }
    if let Some(alias_patch) = alias_patch {
        patch.extend(alias_patch.clone());
    }
    Value::Object(patch)
}

/// Native automatic booking carries options this panel does not expose. Only a real mode
/// change may rewrite them; an unchanged mode must leave the stored booking object intact.
fn changed_booking(current: BookingMode, requested: Option<BookingMode>) -> Option<BookingMode> {
    requested.filter(|mode| *mode != current)
}

#[expect(
    clippy::option_option,
    reason = "Outer absence means unchanged; inner None clears the native value."
)]
fn resource_update_body(
    description: Option<Option<&str>>,
    kind: Option<ResourceKind>,
    capacity: Option<u64>,
    location: Option<Option<&str>>,
    booking: Option<BookingMode>,
    alias_patch: Option<&Map<String, Value>>,
    delegate_patch: Option<&Map<String, Value>>,
) -> Value {
    let mut patch = Map::new();
    if let Some(description) = description {
        patch.insert("description".into(), json!(description));
    }
    if let Some(kind) = kind {
        patch.insert("kind".into(), json!(kind.native()));
    }
    if let Some(capacity) = capacity {
        patch.insert(
            "capacity".into(),
            if capacity == 0 {
                Value::Null
            } else {
                json!(capacity)
            },
        );
    }
    if let Some(location) = location {
        patch.insert("location".into(), json!(location));
    }
    if let Some(booking) = booking {
        patch.insert("booking".into(), booking_value(booking));
    }
    if let Some(alias_patch) = alias_patch {
        patch.extend(alias_patch.clone());
    }
    if let Some(delegate_patch) = delegate_patch {
        patch.extend(delegate_patch.clone());
    }
    Value::Object(patch)
}

fn validate_description(value: Option<&str>) -> AppResult<Option<String>> {
    validate_text(value, "description", MAX_DESCRIPTION)
}

fn validate_location(value: Option<&str>) -> AppResult<Option<String>> {
    validate_text(value, "location", MAX_LOCATION)
}

fn validate_text(value: Option<&str>, field: &str, max: usize) -> AppResult<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let value = value.trim();
    if value.len() > max || value.contains('\0') {
        return Err(AppError::invalid(
            "native_directory.invalid_text",
            format!("{field} must be bounded and contain no NUL"),
        ));
    }
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

#[utoipa::path(get, path = "/api/v1/native/groups", tag = "native-directory", operation_id = "native_groups_list", params(TableParams),
    responses((status = 200, body = Page<GroupSummary>)))]
pub(crate) async fn list_groups(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<TableParams>,
) -> AppResult<Json<Page<GroupSummary>>> {
    require_view(&op)?;
    let rows = load_groups(&state).await?;
    let (total, items) = page_rows(&GroupSpec, rows, &params)?;
    Ok(Json(Page {
        total,
        items: items.into_iter().map(|row| row.summary).collect(),
    }))
}

#[utoipa::path(get, path = "/api/v1/native/groups/facets", tag = "native-directory", operation_id = "native_groups_facets", params(FacetQuery),
    responses((status = 200, body = TableFacetPage)))]
pub(crate) async fn group_facets(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<FacetQuery>,
) -> AppResult<Json<TableFacetPage>> {
    require_view(&op)?;
    let rows = load_groups(&state).await?;
    Ok(Json(facet_result(&GroupSpec, &rows, &params)?))
}

#[utoipa::path(get, path = "/api/v1/native/groups/{id}", tag = "native-directory", operation_id = "native_groups_details", params(("id" = String, Path)),
    responses((status = 200, body = GroupDetail), (status = 404)))]
pub(crate) async fn group_details(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<GroupDetail>> {
    require_view(&op)?;
    let domains = state.directory.domains(&state.stalwart).await?;
    let accounts = state.directory.accounts(&state.stalwart).await?;
    let raw = fetch_scoped_account(&state.stalwart, &id, GROUP_TYPE, GROUP_PROPERTIES).await?;
    Ok(Json(project_group(&raw, &domains, &accounts)?))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateGroup {
    /// Full address of the new group; its domain must exist in Stalwart.
    pub(crate) email: String,
    pub(crate) description: Option<String>,
}

#[utoipa::path(post, path = "/api/v1/native/groups", tag = "native-directory", operation_id = "native_groups_create",
    request_body = CreateGroup, responses((status = 201, body = GroupDetail), (status = 409)))]
pub(crate) async fn create_group(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Json(req): Json<CreateGroup>,
) -> AppResult<(StatusCode, Json<GroupDetail>)> {
    require_manage(&op)?;
    let (name, domain) = split_address(&req.email)?;
    let email = format!("{name}@{domain}");
    let description = validate_description(req.description.as_deref())?;
    audit::run(
        &state.db,
        &op,
        "native_directory.group.create",
        &email,
        json!({ "description": description }),
        async {
            let domain_id = state.directory.domain_id(&state.stalwart, &domain).await?;
            state.directory.ensure_free(&state.stalwart, &email).await?;
            let body = group_create_body(&name, &domain_id, description.as_deref());
            let id = create_account(&state.stalwart, body).await?;
            state.directory.invalidate().await;
            let domains = state.directory.domains(&state.stalwart).await?;
            let accounts = state.directory.accounts(&state.stalwart).await?;
            let raw =
                fetch_scoped_account(&state.stalwart, &id, GROUP_TYPE, GROUP_PROPERTIES).await?;
            Ok((
                StatusCode::CREATED,
                Json(project_group(&raw, &domains, &accounts)?),
            ))
        },
    )
    .await
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateGroup {
    /// Empty string removes the description.
    pub(crate) description: Option<String>,
    /// Full alias set; an empty array removes every alias.
    pub(crate) aliases: Option<Vec<String>>,
    /// Alias set the editor saw; required when `aliases` is present.
    pub(crate) expected_aliases: Option<Vec<String>>,
}

#[utoipa::path(patch, path = "/api/v1/native/groups/{id}", tag = "native-directory", operation_id = "native_groups_update",
    params(("id" = String, Path)), request_body = UpdateGroup, responses((status = 200, body = GroupDetail),
        (status = 400), (status = 403), (status = 404), (status = 409, body = crate::error::ErrorBody), (status = 502)))]
pub(crate) async fn update_group(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Json(req): Json<UpdateGroup>,
) -> AppResult<Json<GroupDetail>> {
    require_manage(&op)?;
    let _write = DIRECTORY_WRITES.lock().await;
    let current = fetch_scoped_account(&state.stalwart, &id, GROUP_TYPE, GROUP_PROPERTIES).await?;
    let email = required_str(&current, "emailAddress")?.to_owned();
    if req.description.is_none() && req.aliases.is_none() {
        return Err(AppError::invalid(
            "native_directory.patch_empty",
            "submit at least one editable property",
        ));
    }
    let description = match &req.description {
        Some(value) => Some(validate_description(Some(value))?),
        None => None,
    };
    let domains = state.directory.domains(&state.stalwart).await?;
    let aliases = match (&req.aliases, &req.expected_aliases) {
        (Some(requested), Some(expected)) => {
            let current_addresses: BTreeSet<_> =
                alias_objects(&current, &domains)?.into_keys().collect();
            if normalized_addresses(expected) != current_addresses {
                return Err(aliases_changed());
            }
            Some(alias_patch(&state, &current, requested, &domains).await?)
        }
        (None, None) => None,
        _ => {
            return Err(AppError::invalid(
                "native_directory.precondition",
                "aliases and expected_aliases must be supplied together",
            ));
        }
    };
    let body = group_update_body(description.as_ref().map(Option::as_deref), aliases.as_ref());
    audit::run(
        &state.db,
        &op,
        "native_directory.group.update",
        &email,
        json!({ "description": description, "aliases": req.aliases }),
        async {
            update_scoped_account(&state.stalwart, &id, GROUP_TYPE, body).await?;
            state.directory.invalidate().await;
            let domains = state.directory.domains(&state.stalwart).await?;
            let accounts = state.directory.accounts(&state.stalwart).await?;
            let raw =
                fetch_scoped_account(&state.stalwart, &id, GROUP_TYPE, GROUP_PROPERTIES).await?;
            Ok(Json(project_group(&raw, &domains, &accounts)?))
        },
    )
    .await
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateGroupMember {
    /// Full address of the group shown before the request.
    pub(crate) group_email: String,
    /// The user's primary mailbox address; aliases do not select a member.
    pub(crate) email: String,
    /// `true` adds the user; `false` removes the user.
    pub(crate) member: bool,
}

fn member_id<'a>(accounts: &'a [Value], email: &str) -> AppResult<&'a str> {
    let mut matches = accounts.iter().filter(|row| {
        row["@type"].as_str() == Some(USER_TYPE)
            && row["emailAddress"]
                .as_str()
                .is_some_and(|address| address.eq_ignore_ascii_case(email))
    });
    let row = matches.next().ok_or(AppError::NotFound("mailbox"))?;
    if matches.next().is_some() {
        return Err(AppError::upstream(
            "multiple native users share a primary address",
        ));
    }
    row["id"]
        .as_str()
        .filter(|value| native_id(value))
        .ok_or_else(|| AppError::upstream("invalid native user ID"))
}

fn delegate_ids(accounts: &[Value], emails: &[String]) -> AppResult<Value> {
    let mut ids = BTreeSet::new();
    for email in emails {
        ids.insert(member_id(accounts, email)?.to_owned());
    }
    Ok(Value::Object(
        ids.into_iter().map(|id| (id, Value::Bool(true))).collect(),
    ))
}

fn aliases_changed() -> AppError {
    AppError::conflict(
        "native_directory.aliases_changed",
        "The alias set has changed; refresh before trying again",
    )
}

fn delegates_changed() -> AppError {
    AppError::conflict(
        "native_directory.delegates_changed",
        "The delegate set has changed; refresh before trying again",
    )
}

fn member_changed() -> AppError {
    AppError::conflict(
        "native_directory.member_changed",
        "The group or membership has changed; refresh before trying again",
    )
}

fn membership_unconfirmed() -> AppError {
    AppError::conflict(
        "native_directory.member_unconfirmed",
        "The membership update could not be verified; refresh before trying again",
    )
}

async fn read_user_memberships(
    stalwart: &crate::stalwart::Stalwart,
    user_id: &str,
    email: &str,
) -> AppResult<BTreeSet<String>> {
    let user = fetch_scoped_account(
        stalwart,
        user_id,
        USER_TYPE,
        &["id", "@type", "emailAddress", "memberGroupIds"],
    )
    .await?;
    if !required_str(&user, "emailAddress")?.eq_ignore_ascii_case(email) {
        return Err(member_changed());
    }
    let Some(groups) = member_group_map(&user)? else {
        return Ok(BTreeSet::new());
    };
    groups
        .iter()
        .map(|(id, value)| {
            if value == &Value::Bool(true) && native_id(id) {
                Ok(id.clone())
            } else {
                Err(AppError::upstream("invalid native group membership"))
            }
        })
        .collect()
}

async fn write_group_membership(
    stalwart: &crate::stalwart::Stalwart,
    group_id: &str,
    user_id: &str,
    request: &UpdateGroupMember,
) -> AppResult<()> {
    let group = fetch_scoped_account(
        stalwart,
        group_id,
        GROUP_TYPE,
        &["id", "@type", "emailAddress"],
    )
    .await?;
    if !required_str(&group, "emailAddress")?.eq_ignore_ascii_case(&request.group_email) {
        return Err(member_changed());
    }
    let before = read_user_memberships(stalwart, user_id, &request.email).await?;
    if before.contains(group_id) == request.member {
        return Err(member_changed());
    }
    let mut expected = before.clone();
    if request.member {
        expected.insert(group_id.to_owned());
    } else {
        expected.remove(group_id);
    }
    let path = format!("memberGroupIds/{group_id}");
    let write = stalwart
        .manage_set(
            "Account",
            json!({"update": {(user_id): {(path): request.member}}}),
        )
        .await;
    let after = read_user_memberships(stalwart, user_id, &request.email)
        .await
        .map_err(|_| membership_unconfirmed())?;
    match (write, after) {
        (Err(error), after) if after == before => Err(error),
        (Ok(_), after) if after == expected => Ok(()),
        _ => Err(membership_unconfirmed()),
    }
}

#[utoipa::path(patch, path = "/api/v1/native/groups/{id}/members", tag = "native-directory",
    operation_id = "native_groups_update_member", params(("id" = String, Path)),
    request_body = UpdateGroupMember, responses((status = 204, description = "Membership was read back"),
        (status = 400), (status = 403), (status = 404), (status = 409, body = crate::error::ErrorBody), (status = 502)))]
pub(crate) async fn update_group_member(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Json(mut request): Json<UpdateGroupMember>,
) -> AppResult<StatusCode> {
    require_membership_write(&op)?;
    let _write = DIRECTORY_WRITES.lock().await;
    if !native_id(&id) {
        return Err(AppError::NotFound("native group"));
    }
    let (name, domain) = split_address(&request.email)?;
    request.email = format!("{name}@{domain}");
    let (name, domain) = split_address(&request.group_email)?;
    request.group_email = format!("{name}@{domain}");
    audit::run(
        &state.db,
        &op,
        "native_directory.group.member.update",
        &request.group_email,
        json!({"email": request.email, "member": request.member}),
        async {
            let accounts = state.directory.accounts(&state.stalwart).await?;
            let user_id = member_id(&accounts, &request.email)?;
            let result = write_group_membership(&state.stalwart, &id, user_id, &request).await;
            state.directory.invalidate().await;
            result.map(|()| StatusCode::NO_CONTENT)
        },
    )
    .await
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct DeleteQuery {
    /// Full account address, as a confirmation.
    pub(crate) confirm: String,
}

#[utoipa::path(delete, path = "/api/v1/native/groups/{id}", tag = "native-directory", operation_id = "native_groups_delete",
    params(("id" = String, Path), DeleteQuery), responses((status = 204), (status = 400), (status = 404)))]
pub(crate) async fn delete_group(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> AppResult<StatusCode> {
    require_manage(&op)?;
    let current = fetch_scoped_account(&state.stalwart, &id, GROUP_TYPE, GROUP_PROPERTIES).await?;
    let email = required_str(&current, "emailAddress")?.to_owned();
    if !query.confirm.eq_ignore_ascii_case(&email) {
        return Err(AppError::invalid(
            "validation.confirm_mismatch",
            "type the full account address to confirm deletion",
        ));
    }
    audit::run(
        &state.db,
        &op,
        "native_directory.group.delete",
        &email,
        json!({}),
        async {
            destroy_scoped_account(&state.stalwart, &id, GROUP_TYPE).await?;
            state.directory.invalidate().await;
            Ok(StatusCode::NO_CONTENT)
        },
    )
    .await
}

#[utoipa::path(get, path = "/api/v1/native/resources", tag = "native-directory", operation_id = "native_resources_list", params(TableParams),
    responses((status = 200, body = Page<ResourceSummary>)))]
pub(crate) async fn list_resources(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<TableParams>,
) -> AppResult<Json<Page<ResourceSummary>>> {
    require_view(&op)?;
    let rows = load_resources(&state).await?;
    let (total, items) = page_rows(&ResourceSpec, rows, &params)?;
    Ok(Json(Page {
        total,
        items: items.into_iter().map(|row| row.summary).collect(),
    }))
}

#[utoipa::path(get, path = "/api/v1/native/resources/facets", tag = "native-directory", operation_id = "native_resources_facets", params(FacetQuery),
    responses((status = 200, body = TableFacetPage)))]
pub(crate) async fn resource_facets(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<FacetQuery>,
) -> AppResult<Json<TableFacetPage>> {
    require_view(&op)?;
    let rows = load_resources(&state).await?;
    Ok(Json(facet_result(&ResourceSpec, &rows, &params)?))
}

#[utoipa::path(get, path = "/api/v1/native/resources/{id}", tag = "native-directory", operation_id = "native_resources_details", params(("id" = String, Path)),
    responses((status = 200, body = ResourceDetail), (status = 404)))]
pub(crate) async fn resource_details(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<ResourceDetail>> {
    require_view(&op)?;
    let domains = state.directory.domains(&state.stalwart).await?;
    let raw =
        fetch_scoped_account(&state.stalwart, &id, RESOURCE_TYPE, RESOURCE_PROPERTIES).await?;
    let accounts = accounts_for_resources(&state, std::slice::from_ref(&raw)).await?;
    Ok(Json(project_resource(&raw, &domains, &accounts)?))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateResource {
    /// Full address of the new resource; its domain must exist in Stalwart.
    pub(crate) email: String,
    pub(crate) description: Option<String>,
    pub(crate) kind: ResourceKind,
    /// Seats or units; absent or 0 means unbounded.
    pub(crate) capacity: Option<u64>,
    pub(crate) location: Option<String>,
    #[serde(default)]
    pub(crate) booking: BookingMode,
}

#[utoipa::path(post, path = "/api/v1/native/resources", tag = "native-directory", operation_id = "native_resources_create",
    request_body = CreateResource, responses((status = 201, body = ResourceDetail), (status = 409)))]
pub(crate) async fn create_resource(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Json(req): Json<CreateResource>,
) -> AppResult<(StatusCode, Json<ResourceDetail>)> {
    require_manage(&op)?;
    let (name, domain) = split_address(&req.email)?;
    let email = format!("{name}@{domain}");
    let description = validate_description(req.description.as_deref())?;
    let location = validate_location(req.location.as_deref())?;
    let capacity = req.capacity.filter(|capacity| *capacity > 0);
    audit::run(
        &state.db,
        &op,
        "native_directory.resource.create",
        &email,
        json!({
            "description": description,
            "kind": req.kind,
            "capacity": capacity,
            "location": location,
            "booking": req.booking,
        }),
        async {
            let domain_id = state.directory.domain_id(&state.stalwart, &domain).await?;
            state.directory.ensure_free(&state.stalwart, &email).await?;
            let body = resource_create_body(
                &name,
                &domain_id,
                description.as_deref(),
                req.kind,
                capacity,
                location.as_deref(),
                req.booking,
            );
            let id = create_account(&state.stalwart, body).await?;
            state.directory.invalidate().await;
            let domains = state.directory.domains(&state.stalwart).await?;
            let accounts = state.directory.accounts(&state.stalwart).await?;
            let raw =
                fetch_scoped_account(&state.stalwart, &id, RESOURCE_TYPE, RESOURCE_PROPERTIES)
                    .await?;
            Ok((
                StatusCode::CREATED,
                Json(project_resource(&raw, &domains, &accounts)?),
            ))
        },
    )
    .await
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateResource {
    /// Empty string removes the description.
    pub(crate) description: Option<String>,
    pub(crate) kind: Option<ResourceKind>,
    /// 0 removes the capacity limit.
    pub(crate) capacity: Option<u64>,
    /// Empty string removes the location.
    pub(crate) location: Option<String>,
    pub(crate) booking: Option<BookingMode>,
    /// Full alias set; an empty array removes every alias.
    pub(crate) aliases: Option<Vec<String>>,
    /// Full delegate set by primary mailbox address; an empty array removes every delegate.
    pub(crate) delegates: Option<Vec<String>>,
    /// Delegate set the editor saw; required when `delegates` is present.
    pub(crate) expected_delegates: Option<Vec<String>>,
    /// Alias set the editor saw; required when `aliases` is present.
    pub(crate) expected_aliases: Option<Vec<String>>,
}

#[utoipa::path(patch, path = "/api/v1/native/resources/{id}", tag = "native-directory", operation_id = "native_resources_update",
    params(("id" = String, Path)), request_body = UpdateResource, responses((status = 200, body = ResourceDetail),
        (status = 400), (status = 403), (status = 404), (status = 409, body = crate::error::ErrorBody), (status = 502)))]
pub(crate) async fn update_resource(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Json(req): Json<UpdateResource>,
) -> AppResult<Json<ResourceDetail>> {
    require_manage(&op)?;
    let _write = DIRECTORY_WRITES.lock().await;
    let current =
        fetch_scoped_account(&state.stalwart, &id, RESOURCE_TYPE, RESOURCE_PROPERTIES).await?;
    let email = required_str(&current, "emailAddress")?.to_owned();
    let description = match &req.description {
        Some(value) => Some(validate_description(Some(value))?),
        None => None,
    };
    let location = validate_location(req.location.as_deref())?;
    let current_booking = booking_mode(&current)?;
    let booking = changed_booking(current_booking, req.booking);
    if req.description.is_none()
        && req.kind.is_none()
        && req.capacity.is_none()
        && req.location.is_none()
        && booking.is_none()
        && req.aliases.is_none()
        && req.delegates.is_none()
    {
        return Err(AppError::invalid(
            "native_directory.patch_empty",
            "submit at least one editable property",
        ));
    }
    if req.delegates.is_some() {
        require_membership_write(&op)?;
    }
    let domains = state.directory.domains(&state.stalwart).await?;
    let aliases = match (&req.aliases, &req.expected_aliases) {
        (Some(requested), Some(expected)) => {
            let current_addresses: BTreeSet<_> =
                alias_objects(&current, &domains)?.into_keys().collect();
            if normalized_addresses(expected) != current_addresses {
                return Err(aliases_changed());
            }
            Some(alias_patch(&state, &current, requested, &domains).await?)
        }
        (None, None) => None,
        _ => {
            return Err(AppError::invalid(
                "native_directory.precondition",
                "aliases and expected_aliases must be supplied together",
            ));
        }
    };
    let delegates = match (&req.delegates, &req.expected_delegates) {
        (Some(requested), Some(expected)) => {
            let accounts = state.directory.accounts(&state.stalwart).await?;
            let expected_ids: BTreeSet<_> = delegate_ids(&accounts, expected)?
                .as_object()
                .map(|map| map.keys().cloned().collect())
                .unwrap_or_default();
            if expected_ids != current_delegate_ids(&current)? {
                return Err(delegates_changed());
            }
            for address in requested {
                let user_id = member_id(&accounts, address)?;
                let fresh = fetch_scoped_account(
                    &state.stalwart,
                    user_id,
                    USER_TYPE,
                    &["id", "@type", "emailAddress"],
                )
                .await
                .map_err(|_| delegates_changed())?;
                if !required_str(&fresh, "emailAddress")?.eq_ignore_ascii_case(address) {
                    return Err(delegates_changed());
                }
            }
            let requested_ids: BTreeSet<_> = delegate_ids(&accounts, requested)?
                .as_object()
                .map(|map| map.keys().cloned().collect())
                .unwrap_or_default();
            Some(delegate_patch(
                &current_delegate_ids(&current)?,
                &requested_ids,
            ))
        }
        (None, None) => None,
        _ => {
            return Err(AppError::invalid(
                "native_directory.precondition",
                "delegates and expected_delegates must be supplied together",
            ));
        }
    };
    let body = resource_update_body(
        description.as_ref().map(Option::as_deref),
        req.kind,
        req.capacity,
        req.location.as_ref().map(|_| location.as_deref()),
        booking,
        aliases.as_ref(),
        delegates.as_ref(),
    );
    audit::run(
        &state.db,
        &op,
        "native_directory.resource.update",
        &email,
        json!({
            "description": description,
            "kind": req.kind,
            "capacity": req.capacity,
            "location": location,
            "booking": booking,
            "aliases": req.aliases,
            "delegates": req.delegates,
        }),
        async {
            update_scoped_account(&state.stalwart, &id, RESOURCE_TYPE, body).await?;
            state.directory.invalidate().await;
            let domains = state.directory.domains(&state.stalwart).await?;
            let raw =
                fetch_scoped_account(&state.stalwart, &id, RESOURCE_TYPE, RESOURCE_PROPERTIES)
                    .await?;
            let accounts = accounts_for_resources(&state, std::slice::from_ref(&raw)).await?;
            Ok(Json(project_resource(&raw, &domains, &accounts)?))
        },
    )
    .await
}

#[utoipa::path(delete, path = "/api/v1/native/resources/{id}", tag = "native-directory", operation_id = "native_resources_delete",
    params(("id" = String, Path), DeleteQuery), responses((status = 204), (status = 400), (status = 404)))]
pub(crate) async fn delete_resource(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> AppResult<StatusCode> {
    require_manage(&op)?;
    let current =
        fetch_scoped_account(&state.stalwart, &id, RESOURCE_TYPE, RESOURCE_PROPERTIES).await?;
    let email = required_str(&current, "emailAddress")?.to_owned();
    if !query.confirm.eq_ignore_ascii_case(&email) {
        return Err(AppError::invalid(
            "validation.confirm_mismatch",
            "type the full account address to confirm deletion",
        ));
    }
    audit::run(
        &state.db,
        &op,
        "native_directory.resource.delete",
        &email,
        json!({}),
        async {
            destroy_scoped_account(&state.stalwart, &id, RESOURCE_TYPE).await?;
            state.directory.invalidate().await;
            Ok(StatusCode::NO_CONTENT)
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{Delegation, Role};
    use crate::stalwart::Stalwart;
    use axum::routing::post;
    use std::sync::Mutex;
    use tokio::sync::Mutex as AsyncMutex;

    fn domains() -> Domains {
        Domains::from([
            ("d1".to_owned(), "example.org".to_owned()),
            ("d2".to_owned(), "example.com".to_owned()),
        ])
    }

    fn group_fixture() -> Value {
        json!({
            "id": "g1",
            "@type": "Group",
            "name": "support",
            "domainId": "d1",
            "emailAddress": "support@example.org",
            "description": "Support team",
            "createdAt": "2026-01-02T03:04:05Z",
            "aliases": { "0": { "name": "help", "domainId": "d2" } },
            "roles": { "@type": "Default" },
            "permissions": { "enabledPermissions": { "impersonate": true } },
            "quotas": { "maxDiskQuota": 12345 },
            "credentials": { "0": { "@type": "Password", "secret": "PRIVATE_SENTINEL" } }
        })
    }

    fn resource_fixture() -> Value {
        json!({
            "id": "r1",
            "@type": "Resource",
            "name": "boardroom",
            "domainId": "d1",
            "emailAddress": "boardroom@example.org",
            "description": "Board room",
            "createdAt": "2026-01-03T04:05:06Z",
            "kind": "room",
            "capacity": 12,
            "location": "Floor 2",
            "booking": {
                "@type": "Automatic",
                "allowConflicts": false,
                "allowRecurring": true,
                "allowExternal": false,
                "bookingWindow": 86_400_000,
                "maxDuration": 3_600_000
            },
            "aliases": { "0": { "name": "board", "domainId": "d1" } },
            "delegateIds": { "u1": true },
            "roles": { "@type": "Default" },
            "permissions": { "enabledPermissions": { "impersonate": true } },
            "quotas": { "maxDiskQuota": 12345 }
        })
    }

    fn member_account() -> Value {
        json!({
            "id": "u1",
            "@type": "User",
            "name": "alice",
            "domainId": "d1",
            "emailAddress": "alice@example.org",
            "memberGroupIds": { "g1": true }
        })
    }

    #[test]
    fn group_projection_uses_exact_native_fields_and_fails_closed() {
        let domains = domains();
        let group = project_group(&group_fixture(), &domains, &[member_account()]).unwrap();
        assert_eq!(group.summary.id, "g1");
        assert_eq!(group.summary.email, "support@example.org");
        assert_eq!(group.summary.domain, "example.org");
        assert_eq!(group.summary.description.as_deref(), Some("Support team"));
        assert_eq!(group.summary.aliases, vec!["help@example.com".to_owned()]);
        assert_eq!(group.summary.member_count, 1);
        assert_eq!(group.members, vec!["alice@example.org".to_owned()]);
        assert_eq!(
            group.created_at.map(|at| at.to_rfc3339()),
            Some("2026-01-02T03:04:05+00:00".to_owned())
        );

        let json = serde_json::to_string(&group).unwrap();
        for secret in [
            "PRIVATE_SENTINEL",
            "credentials",
            "permissions",
            "roles",
            "quotas",
        ] {
            assert!(!json.contains(secret), "projection leaked {secret}");
        }

        for (mut fixture, label) in [
            (group_fixture(), "missing name"),
            (group_fixture(), "missing domainId"),
            (group_fixture(), "malformed alias"),
            (group_fixture(), "wrong type"),
            (group_fixture(), "address mismatch"),
        ] {
            match label {
                "missing name" => {
                    let _ = fixture.as_object_mut().unwrap().remove("name");
                }
                "missing domainId" => {
                    let _ = fixture.as_object_mut().unwrap().remove("domainId");
                }
                "malformed alias" => {
                    fixture["aliases"]["0"] = json!("not-an-object");
                }
                "wrong type" => {
                    fixture["@type"] = json!("User");
                }
                "address mismatch" => {
                    fixture["emailAddress"] = json!("other@example.org");
                }
                _ => unreachable!(),
            }
            assert!(
                project_group(&fixture, &domains, &[]).is_err(),
                "{label} must fail closed"
            );
        }
    }

    #[test]
    fn resource_projection_uses_exact_native_fields_and_fails_closed() {
        let domains = domains();
        let resource =
            project_resource(&resource_fixture(), &domains, &[member_account()]).unwrap();
        assert_eq!(resource.summary.id, "r1");
        assert_eq!(resource.summary.email, "boardroom@example.org");
        assert_eq!(resource.summary.kind, ResourceKind::Room);
        assert_eq!(resource.summary.capacity, Some(12));
        assert_eq!(resource.summary.location.as_deref(), Some("Floor 2"));
        assert_eq!(resource.summary.booking, BookingMode::Automatic);
        assert_eq!(
            resource.summary.aliases,
            vec!["board@example.org".to_owned()]
        );
        assert_eq!(
            resource.summary.delegates,
            vec!["alice@example.org".to_owned()]
        );

        let json = serde_json::to_string(&resource).unwrap();
        for secret in ["delegateIds", "permissions", "roles", "quotas"] {
            assert!(!json.contains(secret), "projection leaked {secret}");
        }

        let mut manual = resource_fixture();
        manual["booking"] = json!({ "@type": "Manual" });
        assert_eq!(
            project_resource(&manual, &domains, &[member_account()])
                .unwrap()
                .summary
                .booking,
            BookingMode::Manual
        );

        for (mut fixture, label) in [
            (resource_fixture(), "missing kind"),
            (resource_fixture(), "unknown kind"),
            (resource_fixture(), "wrong-case kind"),
            (resource_fixture(), "wrong capacity"),
            (resource_fixture(), "missing booking"),
            (resource_fixture(), "incomplete automatic booking"),
        ] {
            match label {
                "missing kind" => {
                    let _ = fixture.as_object_mut().unwrap().remove("kind");
                }
                "unknown kind" => {
                    fixture["kind"] = json!("Vehicle");
                }
                "wrong-case kind" => {
                    fixture["kind"] = json!("Room");
                }
                "wrong capacity" => {
                    fixture["capacity"] = json!("twelve");
                }
                "missing booking" => {
                    let _ = fixture.as_object_mut().unwrap().remove("booking");
                }
                "incomplete automatic booking" => {
                    let _ = fixture["booking"]
                        .as_object_mut()
                        .unwrap()
                        .remove("allowExternal");
                }
                _ => unreachable!(),
            }
            assert!(
                project_resource(&fixture, &domains, &[member_account()]).is_err(),
                "{label} must fail closed"
            );
        }
    }

    #[test]
    fn directory_management_capability_is_denied_to_read_only_and_narrowed_tokens() {
        fn operator(role: Role) -> Operator {
            Operator {
                user_id: 1,
                login: "operator".into(),
                name: "Operator".into(),
                role,
                delegation: None,
                csrf_token: "csrf".into(),
                ip: None,
            }
        }
        for role in [Role::Observer, Role::MailSupport, Role::ServerAdmin] {
            assert!(require_view(&operator(role)).is_ok(), "{role:?}");
            assert!(require_manage(&operator(role)).is_err(), "{role:?}");
            assert!(
                require_membership_write(&operator(role)).is_err(),
                "{role:?}"
            );
        }
        for role in [Role::Operator, Role::Admin] {
            assert!(require_view(&operator(role)).is_ok(), "{role:?}");
            assert!(require_manage(&operator(role)).is_ok(), "{role:?}");
        }
        let narrowed = Operator {
            delegation: Some(Delegation {
                token_id: 7,
                capabilities: vec![Capability::ViewDirectory],
            }),
            ..operator(Role::Admin)
        };
        assert!(require_view(&narrowed).is_ok());
        assert!(require_manage(&narrowed).is_err());
        assert!(require_membership_write(&operator(Role::Operator)).is_err());
        assert!(require_membership_write(&operator(Role::Admin)).is_ok());
        let directory_only = Operator {
            delegation: Some(Delegation {
                token_id: 7,
                capabilities: vec![Capability::ViewDirectory, Capability::ManageDirectory],
            }),
            ..operator(Role::Admin)
        };
        assert!(require_manage(&directory_only).is_ok());
        assert!(require_membership_write(&directory_only).is_err());
    }

    struct MockJmap {
        fixture: AsyncMutex<Value>,
        requests: Mutex<Vec<Value>>,
    }

    async fn mock_handler(
        State(mock): State<Arc<MockJmap>>,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        mock.requests.lock().unwrap().push(body.clone());
        let calls = body["methodCalls"].as_array().cloned().unwrap_or_default();
        let mut responses = Vec::with_capacity(calls.len());
        for call in calls {
            let method = call[0].as_str().unwrap_or_default();
            let tag = call[2].clone();
            let args = &call[1];
            let response = if method == "x:Account/set" {
                if let Some(create) = args.get("create") {
                    let created = &create["new"];
                    let mut fixture = mock.fixture.lock().await.clone();
                    for (key, value) in created.as_object().into_iter().flatten() {
                        fixture[key.as_str()] = value.clone();
                    }
                    fixture["id"] = json!("native-1");
                    fixture["emailAddress"] = json!(format!(
                        "{}@{}",
                        fixture["name"].as_str().unwrap_or_default(),
                        "example.org"
                    ));
                    *mock.fixture.lock().await = fixture;
                    json!({ "created": { "new": { "id": "native-1" } } })
                } else if let Some(destroy) = args.get("destroy") {
                    json!({ "destroyed": destroy })
                } else if let Some(update) = args.get("update") {
                    if let Some(fixtures) = mock.fixture.lock().await.as_array_mut() {
                        for row in fixtures {
                            let id = row["id"].as_str().unwrap();
                            if let Some(patch) = update.get(id).and_then(Value::as_object) {
                                for (path, value) in patch {
                                    if let Some(group) = path.strip_prefix("memberGroupIds/") {
                                        let groups = row["memberGroupIds"].as_object_mut().unwrap();
                                        if value == &json!(true) {
                                            groups.insert(group.to_owned(), json!(true));
                                        } else {
                                            groups.remove(group);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let updated = update.as_object().map_or_default(|values| {
                        values
                            .keys()
                            .map(|id| (id.clone(), Value::Null))
                            .collect::<Map<String, Value>>()
                    });
                    json!({ "updated": updated })
                } else {
                    json!({ "updated": {} })
                }
            } else if method == "x:Account/get" {
                let fixture = mock.fixture.lock().await;
                if let Some(rows) = fixture.as_array() {
                    let list = rows
                        .iter()
                        .filter(|row| args["ids"].as_array().unwrap().contains(&row["id"]))
                        .collect::<Vec<_>>();
                    json!({"list": list })
                } else {
                    json!({ "list": [fixture.clone()] })
                }
            } else {
                json!({})
            };
            responses.push(json!([method, response, tag]));
        }
        Json(json!({ "methodResponses": responses }))
    }

    async fn synthetic_client(fixture: Value) -> (Stalwart, Arc<MockJmap>) {
        let mock = Arc::new(MockJmap {
            fixture: AsyncMutex::new(fixture),
            requests: Mutex::new(Vec::new()),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new()
            .route("/jmap/", post(mock_handler))
            .with_state(mock.clone());
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (
            Stalwart::for_test(format!("http://{address}").parse().unwrap()),
            mock,
        )
    }

    fn membership_request(member: bool) -> UpdateGroupMember {
        UpdateGroupMember {
            group_email: "support@example.org".into(),
            email: "alice@example.org".into(),
            member,
        }
    }

    #[test]
    fn membership_resolves_only_the_exact_user_primary_address() {
        let rows = [group_fixture(), resource_fixture(), member_account()];
        assert_eq!(member_id(&rows, "ALICE@example.org").unwrap(), "u1");
        for address in [
            "help@example.com",
            "support@example.org",
            "boardroom@example.org",
            "alice@example.com",
        ] {
            assert!(member_id(&rows, address).is_err());
        }
        assert!(member_id(&[member_account(), member_account()], "alice@example.org").is_err());
    }

    #[tokio::test]
    async fn membership_patches_one_link_and_preserves_every_other_field() {
        let mut user = member_account();
        user["memberGroupIds"] = json!({"g2": true});
        user["roles"] = json!({"@type": "User"});
        user["aliases"] = json!({"0": {"name": "a", "domainId": "d1"}});
        let original = json!([group_fixture(), user]);
        let (client, mock) = synthetic_client(original.clone()).await;
        write_group_membership(&client, "g1", "u1", &membership_request(true))
            .await
            .unwrap();
        assert_eq!(
            mock.fixture.lock().await[1]["memberGroupIds"],
            json!({"g1": true, "g2": true})
        );
        write_group_membership(&client, "g1", "u1", &membership_request(false))
            .await
            .unwrap();
        assert_eq!(*mock.fixture.lock().await, original);
        let writes: Vec<Value> = mock
            .requests
            .lock()
            .unwrap()
            .iter()
            .flat_map(|request| request["methodCalls"].as_array().into_iter().flatten())
            .filter(|call| call[0] == "x:Account/set")
            .map(|call| call[1].clone())
            .collect();
        assert_eq!(
            writes,
            [
                json!({"update": {"u1": {"memberGroupIds/g1": true}}}),
                json!({"update": {"u1": {"memberGroupIds/g1": false}}})
            ]
        );
    }

    #[tokio::test]
    async fn membership_rejects_stale_addresses_and_an_already_present_link() {
        let (client, mock) = synthetic_client(json!([group_fixture(), member_account()])).await;
        let mut moved = membership_request(false);
        moved.group_email = "moved@example.org".into();
        let mut wrong_user = membership_request(false);
        wrong_user.email = "wrong@example.org".into();
        for change in [moved, wrong_user, membership_request(true)] {
            let error = write_group_membership(&client, "g1", "u1", &change)
                .await
                .unwrap_err();
            assert_eq!(error.code(), "native_directory.member_changed");
        }
        assert!(
            mock.requests
                .lock()
                .unwrap()
                .iter()
                .flat_map(|request| request["methodCalls"].as_array().into_iter().flatten())
                .all(|call| call[0] == "x:Account/get")
        );
    }

    #[test]
    fn directory_update_bodies_carry_only_requested_aliases_and_delegates() {
        let alias_patch = Map::from_iter([(
            "aliases/0".to_owned(),
            json!({ "name": "help", "domainId": "d2" }),
        )]);
        let delegate_patch = Map::from_iter([("delegateIds/u1".to_owned(), json!(true))]);
        assert_eq!(
            group_update_body(Some(Some("Support")), Some(&alias_patch)),
            json!({ "description": "Support", "aliases/0": { "name": "help", "domainId": "d2" } })
        );
        assert_eq!(group_update_body(None, Some(&Map::new())), json!({}));
        assert_eq!(
            resource_update_body(
                None,
                None,
                None,
                None,
                None,
                Some(&alias_patch),
                Some(&delegate_patch)
            ),
            json!({
                "aliases/0": { "name": "help", "domainId": "d2" },
                "delegateIds/u1": true
            })
        );
    }

    #[test]
    fn alias_metadata_and_delegate_sets_are_read_back_exactly() {
        let mut group = group_fixture();
        group["aliases"]["0"]["enable"] = json!(false);
        group["aliases"]["0"]["description"] = json!("legacy alias");
        let objects = alias_objects(&group, &domains()).unwrap();
        assert_eq!(objects["help@example.com"].1["enable"], json!(false));
        assert_eq!(
            objects["help@example.com"].1["description"],
            json!("legacy alias")
        );
        assert_eq!(
            normalized_addresses(&[" Help@Example.COM ".to_owned()]),
            BTreeSet::from(["help@example.com".to_owned()])
        );
        let mut resource = resource_fixture();
        resource["delegateIds"] = json!({ "u1": true, "u2": true });
        assert_eq!(
            current_delegate_ids(&resource).unwrap(),
            BTreeSet::from(["u1".to_owned(), "u2".to_owned()])
        );
        resource["delegateIds"] = json!({ "u1": false });
        assert!(current_delegate_ids(&resource).is_err());
    }

    #[test]
    fn delegate_patch_changes_only_the_difference() {
        let current = BTreeSet::from(["a".to_owned()]);
        assert_eq!(
            delegate_patch(&current, &BTreeSet::from(["a".to_owned(), "b".to_owned()])),
            Map::from_iter([("delegateIds/b".to_owned(), json!(true))])
        );
        assert_eq!(
            delegate_patch(&current, &BTreeSet::new()),
            Map::from_iter([("delegateIds/a".to_owned(), json!(false))])
        );
    }

    #[test]
    fn delegates_resolve_only_user_primary_addresses() {
        let accounts = [member_account(), group_fixture()];
        assert_eq!(
            delegate_ids(
                &accounts,
                &[
                    "ALICE@example.org".to_owned(),
                    "alice@example.org".to_owned()
                ]
            )
            .unwrap(),
            json!({ "u1": true })
        );
        assert!(delegate_ids(&[group_fixture()], &["support@example.org".to_owned()]).is_err());
        assert!(delegate_ids(&accounts, &["missing@example.org".to_owned()]).is_err());
    }

    #[test]
    fn resource_projection_skips_an_unknown_delegate() {
        let mut resource = resource_fixture();
        resource["delegateIds"] = json!({ "missing": true, "u1": true });
        let detail = project_resource(&resource, &domains(), &[member_account()]).unwrap();
        assert_eq!(detail.summary.delegates, vec!["alice@example.org"]);
    }

    #[tokio::test]
    async fn group_update_and_delete_send_the_exact_native_actions() {
        let (client, mock) = synthetic_client(group_fixture()).await;
        update_scoped_account(
            &client,
            "g1",
            GROUP_TYPE,
            group_update_body(Some(None), None),
        )
        .await
        .unwrap();
        destroy_scoped_account(&client, "g1", GROUP_TYPE)
            .await
            .unwrap();

        let requests = mock.requests.lock().unwrap();
        let mut writes = requests
            .iter()
            .flat_map(|request| request["methodCalls"].as_array().into_iter().flatten())
            .filter(|call| call[0] == "x:Account/set");
        let update = writes.next().expect("update write");
        assert_eq!(update[1]["update"]["g1"]["description"], Value::Null);
        let destroy = writes.next().expect("destroy write");
        assert_eq!(destroy[1]["destroy"][0], "g1");
        assert!(writes.next().is_none());
    }

    #[tokio::test]
    async fn mismatched_identity_or_kind_never_reaches_a_write() {
        for (fixture, requested_id, expected_type, label) in [
            (group_fixture(), "other", GROUP_TYPE, "group id mismatch"),
            (group_fixture(), "g1", RESOURCE_TYPE, "group kind mismatch"),
            (
                resource_fixture(),
                "other",
                RESOURCE_TYPE,
                "resource id mismatch",
            ),
            (
                resource_fixture(),
                "r1",
                GROUP_TYPE,
                "resource kind mismatch",
            ),
        ] {
            let (client, mock) = synthetic_client(fixture).await;
            assert!(
                update_scoped_account(
                    &client,
                    requested_id,
                    expected_type,
                    group_update_body(None, None)
                )
                .await
                .is_err(),
                "{label} update"
            );
            assert!(
                destroy_scoped_account(&client, requested_id, expected_type)
                    .await
                    .is_err(),
                "{label} destroy"
            );
            assert!(
                fetch_scoped_account(&client, requested_id, expected_type, GROUP_PROPERTIES)
                    .await
                    .is_err(),
                "{label} readback"
            );
            let requests = mock.requests.lock().unwrap();
            assert!(
                requests
                    .iter()
                    .flat_map(|request| request["methodCalls"].as_array().into_iter().flatten())
                    .all(|call| call[0] != "x:Account/set"),
                "{label} produced a native write"
            );
        }
    }

    #[test]
    fn unchanged_resource_booking_preserves_native_options() {
        let unchanged = changed_booking(BookingMode::Automatic, Some(BookingMode::Automatic));
        assert_eq!(unchanged, None);
        let body = resource_update_body(None, None, None, None, unchanged, None, None);
        assert!(
            body.get("booking").is_none(),
            "an unchanged mode must not rewrite stored automatic options"
        );

        let changed = changed_booking(BookingMode::Automatic, Some(BookingMode::Manual));
        assert_eq!(changed, Some(BookingMode::Manual));
        let body = resource_update_body(None, None, None, None, changed, None, None);
        assert_eq!(body["booking"]["@type"], "Manual");
    }

    #[tokio::test]
    async fn group_create_and_readback_sends_only_the_version_fields() {
        let (client, mock) = synthetic_client(json!({})).await;
        let body = group_create_body("support", "d1", Some("Support team"));
        let id = create_account(&client, body).await.unwrap();
        assert_eq!(id, "native-1");
        let raw = fetch_scoped_account(&client, &id, GROUP_TYPE, GROUP_PROPERTIES)
            .await
            .unwrap();
        let group = project_group(&raw, &domains(), &[]).unwrap();
        assert_eq!(group.summary.email, "support@example.org");
        assert_eq!(group.summary.description.as_deref(), Some("Support team"));

        let requests = mock.requests.lock().unwrap();
        let set = &requests[0]["methodCalls"][0];
        assert_eq!(set[0], "x:Account/set");
        let created = &set[1]["create"]["new"];
        let mut keys: Vec<_> = created.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "@type".to_owned(),
                "description".to_owned(),
                "domainId".to_owned(),
                "name".to_owned()
            ],
            "create must send exactly the Stalwart 1.2.2 group fields"
        );
        assert_eq!(created["@type"], "Group");
        assert_eq!(created["name"], "support");
        assert_eq!(created["domainId"], "d1");
    }

    #[tokio::test]
    async fn resource_create_and_readback_sends_only_the_version_fields() {
        let (client, mock) = synthetic_client(json!({})).await;
        let body = resource_create_body(
            "boardroom",
            "d1",
            Some("Board room"),
            ResourceKind::Room,
            Some(12),
            Some("Floor 2"),
            BookingMode::Automatic,
        );
        let id = create_account(&client, body).await.unwrap();
        let raw = fetch_scoped_account(&client, &id, RESOURCE_TYPE, RESOURCE_PROPERTIES)
            .await
            .unwrap();
        let resource = project_resource(&raw, &domains(), &[member_account()]).unwrap();
        assert_eq!(resource.summary.email, "boardroom@example.org");
        assert_eq!(resource.summary.kind, ResourceKind::Room);
        assert_eq!(resource.summary.capacity, Some(12));
        assert_eq!(resource.summary.location.as_deref(), Some("Floor 2"));
        assert_eq!(resource.summary.booking, BookingMode::Automatic);

        let requests = mock.requests.lock().unwrap();
        let set = &requests[0]["methodCalls"][0];
        let created = &set[1]["create"]["new"];
        let mut keys: Vec<_> = created.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "@type".to_owned(),
                "booking".to_owned(),
                "capacity".to_owned(),
                "description".to_owned(),
                "domainId".to_owned(),
                "kind".to_owned(),
                "location".to_owned(),
                "name".to_owned()
            ],
            "create must send exactly the Stalwart 1.2.2 resource fields"
        );
        assert_eq!(created["@type"], "Resource");
        assert_eq!(created["kind"], "room");
        assert_eq!(created["booking"]["@type"], "Automatic");
    }
}
