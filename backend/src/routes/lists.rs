//! Mailing lists: list, details, create, edit, delete.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State, rejection::JsonRejection};
use axum::http::StatusCode;
use axum::routing::get;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::{IntoParams, OpenApi, ToSchema};

use crate::app::AdminState;
use crate::audit;
use crate::auth::{Capability, Operator};
use crate::directory::{
    Domains, LIST_PROPERTIES, addresses_of, alias_addresses, split_address, validate_address,
};
use crate::error::{AppError, AppResult};
use crate::list_admission::{self, ListAdmissionView, SenderPolicy, SetListAdmission};
use crate::page::Page;
use crate::routes::accounts::aliases_value;
use crate::routes::queue::recipient_pointer;
use crate::table_query::{
    FacetQuery, SortDirection, SortValue, TableFacetOption, TableFacetPage, TableParams, TableSpec,
    array_cell, array_sort_value, facet, facet_page, matches as table_matches, needle,
    parse_filters, parse_sort, search_options, sort_rows,
};

/// Visible, filterable, sortable and facetable columns of the mailing-list table.
const COLUMNS: &[&str] = &["email", "description", "member_count", "aliases", "domain"];

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/lists", get(list).post(create))
        .route("/lists/facets", get(list_facets))
        .route("/lists/{id}", get(details).patch(update).delete(delete))
        .route("/lists/{id}/admission", get(admission).put(set_admission))
}

#[derive(OpenApi)]
#[openapi(
    paths(list, list_facets, details, create, update, delete, admission, set_admission),
    components(schemas(
        Page<ListSummary>,
        TableFacetPage,
        TableFacetOption,
        ListSummary,
        ListDetail,
        ListMember,
        MemberKind,
        CreateList,
        UpdateList,
        ListAdmissionView,
        SenderPolicy,
        SetListAdmission,
    ))
)]
pub(crate) struct Api;

/// Who owns a member address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MemberKind {
    /// A mailbox (primary or alias address of an account).
    Mailbox,
    /// A mailing list (its address or one of its aliases).
    List,
    /// An address Stalwart knows nothing about.
    External,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ListMember {
    pub(crate) address: String,
    pub(crate) kind: MemberKind,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ListSummary {
    pub(crate) id: String,
    pub(crate) email: String,
    pub(crate) domain: String,
    pub(crate) description: Option<String>,
    pub(crate) member_count: u32,
    pub(crate) aliases: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ListDetail {
    #[serde(flatten)]
    pub(crate) summary: ListSummary,
    pub(crate) members: Vec<ListMember>,
    /// Number of native reload warnings, present only after a coverage-changing update.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reload_warning_count: Option<u32>,
}

impl ListDetail {
    fn with_reload_warnings(mut self, count: Option<u32>) -> Self {
        self.reload_warning_count = count;
        self
    }
}

fn summary(v: &Value, domains: &Domains) -> ListSummary {
    ListSummary {
        id: v["id"].as_str().unwrap_or_default().to_owned(),
        email: v["emailAddress"].as_str().unwrap_or_default().to_owned(),
        domain: v["domainId"]
            .as_str()
            .and_then(|d| domains.get(d))
            .cloned()
            .unwrap_or_default(),
        description: v["description"].as_str().map(str::to_owned),
        member_count: u32::try_from(v["recipients"].as_object().map_or(0, serde_json::Map::len))
            .unwrap_or(u32::MAX),
        aliases: alias_addresses(v, domains),
    }
}

/// Classify every recipient against the current directory; pure over its inputs.
fn classified_members(
    recipients: &Map<String, Value>,
    accounts: &[Value],
    lists: &[Value],
    domains: &Domains,
) -> Vec<ListMember> {
    let mailboxes: BTreeSet<String> = accounts
        .iter()
        .flat_map(|a| addresses_of(a, domains))
        .collect();
    let list_addresses: BTreeSet<String> = lists
        .iter()
        .flat_map(|l| addresses_of(l, domains))
        .collect();
    let mut members: Vec<ListMember> = recipients
        .keys()
        .map(|address| {
            let address = address.to_lowercase();
            let kind = if mailboxes.contains(&address) {
                MemberKind::Mailbox
            } else if list_addresses.contains(&address) {
                MemberKind::List
            } else {
                MemberKind::External
            };
            ListMember { address, kind }
        })
        .collect();
    members.sort_by(|a, b| a.address.cmp(&b.address));
    members
}

#[utoipa::path(get, path = "/api/v1/lists", tag = "lists", operation_id = "lists_list", params(TableParams),
    responses((status = 200, body = Page<ListSummary>)))]
pub(crate) async fn list(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<TableParams>,
) -> AppResult<Json<Page<ListSummary>>> {
    op.require(Capability::ViewDirectory)?;
    let filters = parse_filters(params.filters.as_deref(), COLUMNS)?;
    let q_needle = needle(params.q.as_deref())?;
    let (column, direction) =
        parse_sort(&ListSpec, params.sort_by.as_deref(), params.sort_direction)?;
    // Load the whole authorized set once, then apply the shared search and filters here.
    let mut rows: Vec<ListRow> = load(&state)
        .await?
        .into_iter()
        .filter(|row| table_matches(&ListSpec, &filters, q_needle.as_deref(), row))
        .collect();
    sort_rows(&ListSpec, column, direction, &mut rows);
    let page = crate::table_query::TablePage::slice(rows, params.page, params.per_page);
    Ok(Json(Page {
        total: page.total,
        items: page.items.into_iter().map(|r| r.summary).collect(),
    }))
}

/// Distinct values of one mailing-list column with their counts.
#[utoipa::path(get, path = "/api/v1/lists/facets", tag = "lists", params(FacetQuery),
    responses((status = 200, body = TableFacetPage)))]
pub(crate) async fn list_facets(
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
        facet(&ListSpec, column, q_needle.as_deref(), &filters, &rows),
        option_needle.as_deref(),
    );
    Ok(Json(facet_page(options, params.page, params.per_page)))
}

/// One mailing list as a table row.
struct ListRow {
    summary: ListSummary,
}

/// Zero-sized [`TableSpec`] for the mailing-list table.
struct ListSpec;

impl TableSpec for ListSpec {
    type Row = ListRow;

    fn columns(&self) -> &'static [&'static str] {
        COLUMNS
    }

    fn value(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        Some(match column {
            "email" => row.summary.email.clone(),
            "description" => row.summary.description.clone().unwrap_or_default(),
            "member_count" => row.summary.member_count.to_string(),
            "aliases" => row.summary.aliases.join(", "),
            "domain" => row.summary.domain.clone(),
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
            "member_count" => SortValue::Number(u64::from(row.summary.member_count)),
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

fn list_row(v: &Value, domains: &Domains) -> ListRow {
    ListRow {
        summary: summary(v, domains),
    }
}

/// Read every mailing list; the shared search, filter and facet routines each apply their rules.
async fn load(state: &AdminState) -> AppResult<Vec<ListRow>> {
    let domains = state.directory.domains(&state.stalwart).await?;
    Ok(state
        .directory
        .lists(&state.stalwart)
        .await?
        .iter()
        .map(|v| list_row(v, &domains))
        .collect())
}

/// Read one mailing list with the properties the panel uses.
async fn fetch(state: &AdminState, id: &str) -> AppResult<Value> {
    let got = state
        .stalwart
        .manage(
            "x:MailingList/get",
            json!({ "ids": [id], "properties": LIST_PROPERTIES }),
        )
        .await?;
    got["list"]
        .get(0)
        .cloned()
        .ok_or(AppError::NotFound("mailing list"))
}

async fn detail(state: &AdminState, v: &Value) -> AppResult<ListDetail> {
    let domains = state.directory.domains(&state.stalwart).await?;
    let accounts = state.directory.accounts(&state.stalwart).await?;
    let lists = state.directory.lists(&state.stalwart).await?;
    let recipients = v["recipients"].as_object().cloned().unwrap_or_default();
    Ok(ListDetail {
        summary: summary(v, &domains),
        members: classified_members(&recipients, &accounts, &lists, &domains),
        reload_warning_count: None,
    })
}

#[utoipa::path(get, path = "/api/v1/lists/{id}", tag = "lists", operation_id = "lists_details", params(("id" = String, Path)),
    responses((status = 200, body = ListDetail), (status = 404)))]
pub(crate) async fn details(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<ListDetail>> {
    op.require(Capability::ViewDirectory)?;
    Ok(Json(detail(&state, &fetch(&state, &id).await?).await?))
}

#[utoipa::path(get, path = "/api/v1/lists/{id}/admission", tag = "lists", operation_id = "lists_admission", params(("id" = String, Path)),
    responses((status = 200, body = ListAdmissionView), (status = 404)))]
pub(crate) async fn admission(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<ListAdmissionView>> {
    op.require(Capability::ViewDirectory)?;
    Ok(Json(list_admission::get(&state, &id).await?))
}

fn admission_body(
    body: Result<Json<SetListAdmission>, JsonRejection>,
) -> AppResult<SetListAdmission> {
    let Json(request) = body.map_err(|_| {
        AppError::invalid(
            "lists.admission_invalid",
            "Submit a valid list admission request",
        )
    })?;
    if !request.confirm {
        return Err(AppError::invalid(
            "lists.admission_invalid",
            "Explicit confirmation is required",
        ));
    }
    Ok(request)
}

#[utoipa::path(put, path = "/api/v1/lists/{id}/admission", tag = "lists", operation_id = "lists_set_admission", params(("id" = String, Path)),
    request_body = SetListAdmission, responses((status = 200, body = ListAdmissionView), (status = 400), (status = 409)))]
pub(crate) async fn set_admission(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    body: Result<Json<SetListAdmission>, JsonRejection>,
) -> AppResult<Json<ListAdmissionView>> {
    op.require(Capability::ManageDirectory)?;
    op.require(Capability::ManageServer)?;
    op.require(Capability::RunServerActions)?;
    let request = admission_body(body)?;
    let details = json!({"policy": &request.policy, "revision": &request.revision});
    audit::run(&state.db, &op, "list.admission.set", &id, details, async {
        Ok(Json(list_admission::set(&state, &id, request).await?))
    })
    .await
}

/// Recipient map of a list (`address → true`); every address is validated and normalized.
fn recipients_value(members: &[String]) -> AppResult<Map<String, Value>> {
    let mut out = Map::new();
    for address in members {
        out.insert(validate_address(address)?, Value::Bool(true));
    }
    Ok(out)
}

/// Native pointer entries for one membership change: `recipients/<address>` set
/// to `true` for additions and removed with `null` for deletions. The native
/// handler merges these keys into the current object under its revision, so a
/// concurrent change to another address survives.
///
/// The native map keeps the spelling it was given. A normalized address is
/// therefore resolved against the keys already stored: an addition of an
/// address that exists under any casing is skipped instead of creating a
/// case-variant duplicate, and a deletion targets the stored key, not the
/// normalized form that would miss it.
fn membership_patch(current: &Value, added: &[String], removed: &[String]) -> Vec<(String, Value)> {
    // Every spelling the native map holds for one normalized address: the map
    // can carry more than one case variant, and each has to be addressed.
    let mut stored: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(recipients) = current["recipients"].as_object() {
        for key in recipients.keys() {
            stored
                .entry(key.to_lowercase())
                .or_default()
                .push(key.clone());
        }
    }
    let mut entries: Vec<(String, Value)> = added
        .iter()
        .filter(|address| !stored.contains_key(*address))
        .map(|address| (recipient_pointer(address), Value::Bool(true)))
        .collect();
    for address in removed {
        if let Some(keys) = stored.get(address) {
            entries.extend(keys.iter().map(|key| (recipient_pointer(key), Value::Null)));
        }
    }
    entries
}

/// Normalized, de-duplicated membership delta. An address cannot be added and
/// removed by the same request; that intent is contradictory, not a merge.
fn membership_delta(
    add: Option<&[String]>,
    remove: Option<&[String]>,
) -> AppResult<(Vec<String>, Vec<String>)> {
    let added = add.map(member_addresses).transpose()?.unwrap_or_default();
    let removed = remove
        .map(member_addresses)
        .transpose()?
        .unwrap_or_default();
    if let Some(overlap) = added.iter().find(|address| removed.contains(address)) {
        return Err(AppError::invalid(
            "lists.invalid_request",
            format!("an address cannot be added and removed in one request: {overlap}"),
        ));
    }
    Ok((added, removed))
}

/// Normalized, de-duplicated addresses of one membership change, in request order.
fn member_addresses(members: &[String]) -> AppResult<Vec<String>> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for address in members {
        let address = validate_address(address)?;
        if seen.insert(address.clone()) {
            out.push(address);
        }
    }
    Ok(out)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateList {
    /// Full address of the new list; its domain must exist in Stalwart.
    pub(crate) email: String,
    pub(crate) description: Option<String>,
    /// Initial members; an address need not exist in the directory to receive mail.
    pub(crate) members: Vec<String>,
    /// Additional addresses of the list itself.
    pub(crate) aliases: Option<Vec<String>>,
}

fn list_body<T>(body: Result<Json<T>, JsonRejection>) -> AppResult<T> {
    body.map(|Json(value)| value).map_err(|_| {
        AppError::invalid(
            "lists.invalid_request",
            "submit a valid mailing list request with only documented fields",
        )
    })
}

#[utoipa::path(post, path = "/api/v1/lists", tag = "lists", operation_id = "lists_create", request_body = CreateList,
    responses((status = 201, body = ListDetail), (status = 400), (status = 409)))]
pub(crate) async fn create(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    body: Result<Json<CreateList>, JsonRejection>,
) -> AppResult<(StatusCode, Json<ListDetail>)> {
    op.require(Capability::ManageDirectory)?;
    let req = list_body(body)?;
    let (name, domain) = split_address(&req.email)?;
    let email = format!("{name}@{domain}");
    let details = json!({
        "description": &req.description,
        "members": &req.members,
        "aliases": &req.aliases,
    });
    audit::run(&state.db, &op, "list.create", &email, details, async {
        let lock = list_admission::lock(&state).await?;
        list_admission::under_lock(lock, async {
            let domain_id = state.directory.domain_id(&state.stalwart, &domain).await?;
            state.directory.ensure_free(&state.stalwart, &email).await?;
            let recipients = recipients_value(&req.members)?;
            let aliases =
                aliases_value(&state, &[], req.aliases.as_deref().unwrap_or_default()).await?;
            let body = json!({
                "@type": "MailingList",
                "name": name,
                "domainId": domain_id,
                "description": req.description.as_deref().map(str::trim).filter(|d| !d.is_empty()),
                "recipients": Value::Object(recipients),
                "aliases": aliases,
            });
            let mut prospective = body.clone();
            prospective["id"] = json!("starmin-prospective-list");
            prospective["emailAddress"] = json!(email);
            list_admission::topology::guard(
                &state,
                list_admission::topology::Change::Create(prospective),
            )
            .await?;
            let created = state
                .stalwart
                .manage_set("MailingList", json!({ "create": { "new": body } }))
                .await?;
            state.directory.invalidate().await;
            let id = created["created"]["new"]["id"]
                .as_str()
                .ok_or_else(|| AppError::upstream("no id for the created list"))?;
            Ok((
                StatusCode::CREATED,
                Json(detail(&state, &fetch(&state, id).await?).await?),
            ))
        })
        .await
    })
    .await
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateList {
    /// Empty string removes the description.
    pub(crate) description: Option<String>,
    /// Members to add; each address is validated and normalized.
    pub(crate) add_members: Option<Vec<String>>,
    /// Members to remove; an address that is not a member is ignored.
    pub(crate) remove_members: Option<Vec<String>>,
    /// Full set of alias addresses; replaces the current one.
    pub(crate) aliases: Option<Vec<String>>,
}

fn has_members(members: Option<&[String]>) -> bool {
    members.is_some_and(|items| !items.is_empty())
}

/// A coverage-changing update returns the total warnings from both reloads.
#[utoipa::path(patch, path = "/api/v1/lists/{id}", tag = "lists", operation_id = "lists_update", params(("id" = String, Path)),
    request_body = UpdateList, responses((status = 200, body = ListDetail), (status = 400), (status = 409)))]
pub(crate) async fn update(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    body: Result<Json<UpdateList>, JsonRejection>,
) -> AppResult<Json<ListDetail>> {
    op.require(Capability::ManageDirectory)?;
    let req = list_body(body)?;
    let topology_change = req.aliases.is_some()
        || has_members(req.add_members.as_deref())
        || has_members(req.remove_members.as_deref());
    let lock = list_admission::lock(&state).await?;
    let current = fetch(&state, &id).await?;
    let domains = state.directory.domains(&state.stalwart).await?;
    let email = current["emailAddress"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let (added, removed) =
        membership_delta(req.add_members.as_deref(), req.remove_members.as_deref())?;
    let details = json!({
        "description": &req.description,
        "aliases": &req.aliases,
        "added_members": &added,
        "removed_members": &removed,
        "before": {
            "members": current["recipients"]
                .as_object()
                .map(|recipients| recipients.keys().cloned().collect::<Vec<_>>())
                .unwrap_or_default(),
            "aliases": alias_addresses(&current, &domains),
        },
    });
    audit::run(
        &state.db,
        &op,
        "list.update",
        &email,
        details,
        list_admission::under_lock(
            lock,
            Box::pin(async {
                let mut patch = Map::new();
                if let Some(d) = &req.description {
                    let d = d.trim();
                    patch.insert(
                        "description".into(),
                        if d.is_empty() { Value::Null } else { d.into() },
                    );
                }
                // Membership is patched one address at a time, never as a whole
                // replacement: the native handler merges these keys into the current
                // object under its revision, so a concurrent addition to another
                // address survives instead of being dropped by a stale full set.
                for (key, value) in membership_patch(&current, &added, &removed) {
                    patch.insert(key, value);
                }
                if let Some(aliases) = &req.aliases {
                    patch.insert(
                        "aliases".into(),
                        aliases_value(&state, &alias_addresses(&current, &domains), aliases)
                            .await?,
                    );
                }
                let mut reload_warning_count = None;
                if !patch.is_empty() {
                    let transition = if topology_change {
                        list_admission::topology::prepare_update(&state, &op, &id, &current, &patch)
                            .await?
                    } else {
                        None
                    };
                    let updated = state
                        .stalwart
                        .manage_set("MailingList", json!({ "update": { &id: patch } }))
                        .await;
                    if let Some(transition) = transition {
                        let warnings = list_admission::topology::finish_after_update(
                            updated,
                            || async {
                                state.directory.invalidate().await;
                                list_admission::topology::finalize_update(&state, transition).await
                            },
                            || list_admission::topology::uncertain_update(&state),
                        )
                        .await?;
                        reload_warning_count = Some(warnings);
                    } else {
                        updated?;
                        state.directory.invalidate().await;
                    }
                }
                let result = async { detail(&state, &fetch(&state, &id).await?).await }.await;
                let result = result.map_err(|error| {
                    if reload_warning_count.is_some() {
                        list_admission::topology::outcome_unknown()
                    } else {
                        error
                    }
                })?;
                Ok(Json(result.with_reload_warnings(reload_warning_count)))
            }),
        ),
    )
    .await
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct DeleteQuery {
    /// Full list address, as a confirmation.
    pub(crate) confirm: String,
}

#[utoipa::path(delete, path = "/api/v1/lists/{id}", tag = "lists", operation_id = "lists_delete", params(("id" = String, Path), DeleteQuery),
    responses((status = 204), (status = 400), (status = 404)))]
pub(crate) async fn delete(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> AppResult<StatusCode> {
    op.require(Capability::ManageDirectory)?;
    let lock = list_admission::lock(&state).await?;
    let current = fetch(&state, &id).await?;
    let email = current["emailAddress"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if !q.confirm.eq_ignore_ascii_case(&email) {
        return Err(AppError::invalid(
            "validation.confirm_mismatch",
            "type the full list address to confirm deletion",
        ));
    }
    let domains = state.directory.domains(&state.stalwart).await?;
    let details = json!({
        "members": current["recipients"].as_object().map(|r| r.keys().cloned().collect::<Vec<_>>()).unwrap_or_default(),
        "aliases": alias_addresses(&current, &domains),
    });
    audit::run(
        &state.db,
        &op,
        "list.delete",
        &email,
        details,
        list_admission::under_lock(lock, async {
            list_admission::topology::guard(&state, list_admission::topology::Change::Delete(&id))
                .await?;
            state
                .stalwart
                .manage_set("MailingList", json!({ "destroy": [&id] }))
                .await?;
            state.directory.invalidate().await;
            Ok(StatusCode::NO_CONTENT)
        }),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;

    #[test]
    fn list_detail_projects_reload_warnings_only_for_changed_coverage() {
        let make_detail = || ListDetail {
            summary: summary(
                &json!({"id":"list", "emailAddress":"list@example.com"}),
                &Domains::new(),
            ),
            members: vec![],
            reload_warning_count: None,
        };
        let ordinary = serde_json::to_value(make_detail().with_reload_warnings(None)).unwrap();
        assert!(ordinary.get("reload_warning_count").is_none());
        let changed = serde_json::to_value(make_detail().with_reload_warnings(Some(2))).unwrap();
        assert_eq!(changed["reload_warning_count"], 2);
        let no_warnings =
            serde_json::to_value(make_detail().with_reload_warnings(Some(0))).unwrap();
        assert_eq!(no_warnings["reload_warning_count"], 0);
    }

    async fn parse_json<T: serde::de::DeserializeOwned>(
        value: Value,
    ) -> Result<Json<T>, axum::extract::rejection::JsonRejection> {
        use axum::extract::FromRequest;
        let request = axum::http::Request::builder()
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(serde_json::to_vec(&value).unwrap()))
            .unwrap();
        Json::<T>::from_request(request, &()).await
    }

    #[tokio::test]
    async fn admission_requires_valid_confirmed_request() {
        for body in [
            json!({"policy": {"mode": "open", "allow": [], "deny": []}, "revision": "r", "confirm": false}),
            json!({"policy": {"mode": "open", "allow": [], "deny": []}, "revision": "r"}),
            json!({"policy": {"mode": "invalid", "allow": [], "deny": []}, "revision": "r", "confirm": true}),
            json!({"policy": {"mode": "open", "allow": [], "deny": []}, "revision": "r", "confirm": true, "extra": true}),
        ] {
            let error = admission_body(parse_json::<SetListAdmission>(body).await).unwrap_err();
            assert_eq!(error.code(), "lists.admission_invalid");
            assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);
        }
        assert!(admission_body(parse_json::<SetListAdmission>(json!({
            "policy": {"mode": "open", "allow": [], "deny": []}, "revision": "r", "confirm": true
        })).await).is_ok());
    }

    #[tokio::test]
    async fn create_rejects_unknown_json_fields_instead_of_ignoring_sender_restrictions() {
        for field in ["senderAcl", "sender_policy", "members_typo"] {
            let mut body = json!({
                "email": "team@example.org",
                "members": ["member@example.org"],
            });
            body[field] = json!({"deny": ["*shop*@example.org"]});
            let error = list_body(parse_json::<CreateList>(body).await)
                .expect_err("unsupported list fields were silently accepted");
            assert_eq!(error.code(), "lists.invalid_request");
            assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);
        }
    }

    #[tokio::test]
    async fn update_rejects_unknown_json_fields_even_with_valid_changes() {
        for field in ["senderAcl", "sender_policy", "members", "members_typo"] {
            let mut body = json!({"description": "Updated description", "add_members": []});
            body[field] = json!({"deny": ["*shop*@example.org"]});
            let error = list_body(parse_json::<UpdateList>(body).await)
                .expect_err("unsupported list fields were silently accepted");
            assert_eq!(error.code(), "lists.invalid_request");
            assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);
        }
    }

    #[tokio::test]
    async fn supported_json_fields_preserve_create_and_partial_update_semantics() {
        let Json(created) = parse_json::<CreateList>(json!({
            "email": "team@example.org", "description": "Team list",
            "members": ["member@example.org"], "aliases": ["all@example.org"],
        }))
        .await
        .unwrap();
        assert_eq!(created.email, "team@example.org");
        assert_eq!(created.members, ["member@example.org"]);
        assert_eq!(created.aliases.unwrap(), ["all@example.org"]);
        let Json(updated) = parse_json::<UpdateList>(json!({"add_members": ["new@example.org"]}))
            .await
            .unwrap();
        assert_eq!(
            updated.add_members,
            Some(vec!["new@example.org".to_owned()])
        );
        assert!(updated.remove_members.is_none());
        assert!(updated.description.is_none());
        assert!(updated.aliases.is_none());
    }

    #[tokio::test]
    async fn rejected_list_requests_have_documented_response_statuses() {
        let create_error = list_body(
            parse_json::<CreateList>(json!({
                "email": "team@example.org", "members": [], "senderAcl": {},
            }))
            .await,
        )
        .unwrap_err();
        let update_error =
            list_body(parse_json::<UpdateList>(json!({"senderAcl": {}})).await).unwrap_err();
        let document = serde_json::to_value(Api::openapi()).unwrap();
        for (path, method, error) in [
            ("/api/v1/lists", "post", create_error),
            ("/api/v1/lists/{id}", "patch", update_error),
        ] {
            let observed_status = error.into_response().status().as_u16().to_string();
            assert!(
                document["paths"][path][method]["responses"]
                    .get(&observed_status)
                    .is_some()
            );
        }
    }

    fn domains() -> Domains {
        Domains::from([("d1".into(), "example.com".into())])
    }

    fn list_test_row(description: Option<&str>, aliases: &[&str]) -> ListRow {
        ListRow {
            summary: ListSummary {
                id: "l1".into(),
                email: "team@example.com".into(),
                domain: "example.com".into(),
                description: description.map(str::to_owned),
                member_count: 2,
                aliases: aliases.iter().map(|a| (*a).to_owned()).collect(),
            },
        }
    }

    /// Confirmed class: an absent description projects `Some("")`, so the empty facet option
    /// counts it and the empty filter value selects it, never the `false`/`0` tokens.
    #[test]
    fn empty_description_cell_facets_and_filters_on_empty_not_on_false_or_zero() {
        let rows = vec![
            list_test_row(Some("Team list"), &[]),
            list_test_row(None, &[]),
        ];
        let options = facet(
            &ListSpec,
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
        assert!(table_matches(&ListSpec, &empty_only, None, &rows[1]));
        assert!(!table_matches(&ListSpec, &empty_only, None, &rows[0]));
        let zero = parse_filters(Some(r#"{"description":["0"]}"#), COLUMNS).unwrap();
        assert!(
            !table_matches(&ListSpec, &zero, None, &rows[1]),
            "0 is not the empty cell"
        );
    }

    #[test]
    fn aliases_empty_array_is_unfiltered_and_a_value_matches_one_address() {
        let row = list_test_row(None, &["a@example.com", "b@example.com"]);
        let cleared = parse_filters(Some(r#"{"aliases":[]}"#), COLUMNS).unwrap();
        assert!(
            cleared.by_column().next().is_none(),
            "empty array is cleared"
        );
        assert!(table_matches(&ListSpec, &cleared, None, &row));

        let one = parse_filters(Some(r#"{"aliases":["b@example.com"]}"#), COLUMNS).unwrap();
        assert!(table_matches(&ListSpec, &one, None, &row));
    }

    /// The confirmed multi-value class for lists: each alias is its own facet option, matched by
    /// exact equality (no substring), deduplicated per row, with the empty cell selectable.
    #[test]
    fn aliases_facet_individual_addresses_without_substring_or_duplicate_matches() {
        let rows = vec![
            list_test_row(None, &["a@example.com", "b@example.com"]),
            list_test_row(None, &["ann@example.com"]),
            list_test_row(None, &["dup@example.com", "dup@example.com"]),
            list_test_row(None, &[]),
        ];
        let options = facet(
            &ListSpec,
            "aliases",
            None,
            &parse_filters(None, COLUMNS).unwrap(),
            &rows,
        );
        let counts: std::collections::BTreeMap<String, u64> =
            options.into_iter().map(|o| (o.value, o.count)).collect();
        assert_eq!(counts.get("a@example.com"), Some(&1));
        assert_eq!(counts.get("ann@example.com"), Some(&1));
        assert_eq!(counts.get("dup@example.com"), Some(&1), "dedup per row");
        assert_eq!(counts.get(""), Some(&1));
        assert!(!counts.contains_key("a@example.com, b@example.com"));

        let one = parse_filters(Some(r#"{"aliases":["a@example.com"]}"#), COLUMNS).unwrap();
        assert!(table_matches(&ListSpec, &one, None, &rows[0]));
        assert!(
            !table_matches(&ListSpec, &one, None, &rows[1]),
            "no substring"
        );
    }

    #[test]
    fn summary_reads_stalwart_shape() {
        let v = json!({
            "id": "l1",
            "emailAddress": "team@example.com",
            "domainId": "d1",
            "description": "Team list",
            "recipients": { "alice@example.com": true, "bob@example.com": true },
            "aliases": { "0": { "name": "Team-Alias", "domainId": "d1" } },
        });
        let s = summary(&v, &domains());
        assert_eq!(s.id, "l1");
        assert_eq!(s.email, "team@example.com");
        assert_eq!(s.domain, "example.com");
        assert_eq!(s.description.as_deref(), Some("Team list"));
        assert_eq!(s.member_count, 2);
        assert_eq!(s.aliases, vec!["team-alias@example.com"]);
    }

    #[test]
    fn classifies_members_by_owner() {
        let accounts = vec![json!({
            "emailAddress": "alice@example.com",
            "aliases": { "0": { "name": "a.alias", "domainId": "d1" } },
        })];
        let lists = vec![json!({
            "emailAddress": "team@example.com",
            "aliases": { "0": { "name": "team-old", "domainId": "d1" } },
        })];
        let recipients: Map<String, Value> = [
            "alice@example.com",
            "a.alias@example.com",
            "team@example.com",
            "team-old@example.com",
            "outsider@external.org",
        ]
        .into_iter()
        .map(|a| (a.to_owned(), Value::Bool(true)))
        .collect();
        let members = classified_members(&recipients, &accounts, &lists, &domains());
        let got: Vec<(&str, MemberKind)> = members
            .iter()
            .map(|m| (m.address.as_str(), m.kind))
            .collect();
        assert_eq!(
            got,
            vec![
                ("a.alias@example.com", MemberKind::Mailbox),
                ("alice@example.com", MemberKind::Mailbox),
                ("outsider@external.org", MemberKind::External),
                ("team-old@example.com", MemberKind::List),
                ("team@example.com", MemberKind::List),
            ]
        );
        assert_eq!(
            serde_json::to_value(MemberKind::External).unwrap(),
            "external"
        );
    }

    #[test]
    fn member_addresses_normalize_deduplicate_and_reject_invalid() {
        let added = member_addresses(&[
            " Bob@Example.com ".to_owned(),
            "bob@example.com".to_owned(),
            "carol@example.com".to_owned(),
        ])
        .unwrap();
        assert_eq!(added, vec!["bob@example.com", "carol@example.com"]);
        let err = member_addresses(&["not-an-address".to_owned()]).unwrap_err();
        assert_eq!(err.code(), "validation.address");
    }

    #[test]
    fn membership_delta_normalizes_and_rejects_an_add_and_remove_of_one_address() {
        let err = membership_delta(
            Some(&["Alice@example.com".to_owned()]),
            Some(&["alice@example.com".to_owned()]),
        )
        .unwrap_err();
        assert_eq!(err.code(), "lists.invalid_request");
        let (added, removed) = membership_delta(
            Some(&[
                "a@example.com".to_owned(),
                " A@Example.com ".to_owned(),
                "b@example.com".to_owned(),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(added, vec!["a@example.com", "b@example.com"]);
        assert_eq!(removed.len(), 0);
    }

    #[test]
    fn membership_update_removes_every_case_variant_of_a_stored_address() {
        let current = json!({"recipients": {"Alice@Example.com": true, "alice@example.com": true}});
        let removed = member_addresses(&["alice@example.com".to_owned()]).unwrap();
        assert_eq!(
            membership_patch(&current, &[], &removed),
            vec![
                ("recipients/Alice@Example.com".to_owned(), Value::Null),
                ("recipients/alice@example.com".to_owned(), Value::Null),
            ]
        );
    }

    #[test]
    fn membership_update_targets_exactly_the_changed_stored_keys() {
        let current = json!({"recipients": {"Alice@Example.com": true, "Kept@Example.com": true}});
        let added =
            member_addresses(&["new@example.com".to_owned(), "KEPT@example.com".to_owned()])
                .unwrap();
        let removed = member_addresses(&[
            "ALICE@example.com".to_owned(),
            "absent@example.com".to_owned(),
        ])
        .unwrap();
        assert_eq!(
            membership_patch(&current, &added, &removed),
            vec![
                ("recipients/new@example.com".to_owned(), Value::Bool(true)),
                ("recipients/Alice@Example.com".to_owned(), Value::Null),
            ]
        );
    }

    #[test]
    fn create_request_deserializes_and_validates() {
        let req: CreateList = serde_json::from_value(json!({
            "email": "Team@Example.com",
            "description": "Team list",
            "members": ["alice@example.com", " Bob@Example.com "],
            "aliases": ["team@example.org"],
        }))
        .unwrap();
        let (name, domain) = split_address(&req.email).unwrap();
        assert_eq!((name.as_str(), domain.as_str()), ("team", "example.com"));
        assert_eq!(req.description.as_deref(), Some("Team list"));
        assert_eq!(req.members.len(), 2);
        assert_eq!(
            req.aliases.as_deref(),
            Some(["team@example.org".to_owned()].as_slice())
        );
        let members = recipients_value(&req.members).unwrap();
        assert_eq!(
            members.keys().cloned().collect::<Vec<_>>(),
            vec!["alice@example.com", "bob@example.com"]
        );
        let err = recipients_value(&["not-an-address".to_owned()]).unwrap_err();
        assert_eq!(err.code(), "validation.address");
    }

    #[test]
    fn update_request_is_partial() {
        let req: UpdateList = serde_json::from_value(json!({
            "add_members": ["alice@example.com"],
            "remove_members": ["bob@example.com"],
        }))
        .unwrap();
        assert!(req.description.is_none());
        assert!(req.aliases.is_none());
        assert_eq!(
            req.add_members.as_deref(),
            Some(["alice@example.com".to_owned()].as_slice())
        );
        assert_eq!(
            req.remove_members.as_deref(),
            Some(["bob@example.com".to_owned()].as_slice())
        );
    }
}
