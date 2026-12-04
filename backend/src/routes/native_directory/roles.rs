//! Stalwart native roles: typed inventory.
//!
//! Only full Starmin administrators may read roles. Role objects are projected directly
//! from the native directory.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use serde::Serialize;
use serde_json::Value;
use utoipa::{OpenApi, ToSchema};

use crate::app::AdminState;
use crate::auth::{Capability, Operator};
use crate::error::{AppError, AppResult};
use crate::page::Page;
use crate::table_query::{
    FacetQuery, SortDirection, SortValue, TableFacetOption, TableFacetPage, TableParams, TableSpec,
    facet, facet_page, matches as table_matches, needle, parse_filters, parse_sort, search_options,
    sort_rows,
};

const ROLE_PROPERTIES: &[&str] = &[
    "description",
    "enabledPermissions",
    "disabledPermissions",
    "roleIds",
];
const ROLE_COLUMNS: &[&str] = &["description", "permissions"];

pub(super) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/native/roles", get(list))
        .route("/native/roles/facets", get(facets))
        .route("/native/roles/{id}", get(details))
}

#[derive(OpenApi)]
#[openapi(
    paths(list, facets, details),
    components(schemas(
        Page<RoleSummary>,
        RoleSummary,
        RoleDetail,
        TableFacetPage,
        TableFacetOption,
    ))
)]
pub(super) struct Api;

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct RoleSummary {
    pub(crate) id: String,
    pub(crate) description: String,
    pub(crate) permission_count: u32,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct RoleDetail {
    #[serde(flatten)]
    pub(crate) summary: RoleSummary,
    pub(crate) enabled_permissions: Vec<String>,
    pub(crate) disabled_permissions: Vec<String>,
    /// Read-only inheritance.
    pub(crate) role_ids: Vec<String>,
}

struct RoleRecord {
    id: String,
    description: String,
    enabled: BTreeSet<String>,
    disabled: BTreeSet<String>,
    role_ids: BTreeSet<String>,
}

impl RoleRecord {
    fn summary(&self) -> RoleSummary {
        RoleSummary {
            id: self.id.clone(),
            description: self.description.clone(),
            permission_count: u32::try_from(self.enabled.len()).unwrap_or(u32::MAX),
        }
    }

    fn detail(&self) -> RoleDetail {
        RoleDetail {
            summary: self.summary(),
            enabled_permissions: self.enabled.iter().cloned().collect(),
            disabled_permissions: self.disabled.iter().cloned().collect(),
            role_ids: self.role_ids.iter().cloned().collect(),
        }
    }
}

fn key_set(value: &Value, key: &str) -> AppResult<BTreeSet<String>> {
    let Some(map) = value.get(key) else {
        return Ok(BTreeSet::new());
    };
    if map.is_null() {
        return Ok(BTreeSet::new());
    }
    let map = map
        .as_object()
        .ok_or_else(|| AppError::upstream(format!("native role {key} is not an object")))?;
    let mut out = BTreeSet::new();
    for (name, enabled) in map {
        if enabled != &Value::Bool(true) {
            return Err(AppError::upstream(format!(
                "native role {key} has a non-boolean member"
            )));
        }
        out.insert(name.clone());
    }
    Ok(out)
}

fn project_role(value: &Value) -> AppResult<RoleRecord> {
    Ok(RoleRecord {
        id: super::required_str(value, "id")?.to_owned(),
        description: super::required_str(value, "description")?.to_owned(),
        enabled: key_set(value, "enabledPermissions")?,
        disabled: key_set(value, "disabledPermissions")?,
        role_ids: key_set(value, "roleIds")?,
    })
}

async fn load_roles(state: &AdminState) -> AppResult<Vec<RoleRecord>> {
    let values = crate::directory::load_all(&state.stalwart, "Role", ROLE_PROPERTIES).await?;
    let mut roles = Vec::with_capacity(values.len());
    for value in &values {
        roles.push(project_role(value)?);
    }
    Ok(roles)
}

async fn fetch_role(state: &AdminState, id: &str) -> AppResult<RoleRecord> {
    let raw =
        super::fetch_scoped_object(&state.stalwart, "Role", id, None, ROLE_PROPERTIES).await?;
    project_role(&raw)
}

fn require_read(op: &Operator) -> AppResult<()> {
    op.require(Capability::ViewServer)
}

struct RoleRow {
    summary: RoleSummary,
}

struct RoleSpec;

impl TableSpec for RoleSpec {
    type Row = RoleRow;

    fn columns(&self) -> &'static [&'static str] {
        ROLE_COLUMNS
    }

    fn value(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        Some(match column {
            "description" => row.summary.description.clone(),
            "permissions" => row.summary.permission_count.to_string(),
            _ => return None,
        })
    }

    fn search_text(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        self.value(row, column)
            .map(|value| crate::table_query::fold(&value))
    }

    fn sort_value(&self, row: &Self::Row, column: &'static str) -> SortValue {
        match column {
            "permissions" => SortValue::Number(u64::from(row.summary.permission_count)),
            _ => SortValue::Text(self.value(row, column).unwrap_or_default()),
        }
    }

    fn key(&self, row: &Self::Row) -> String {
        row.summary.id.clone()
    }

    fn default_sort(&self) -> &'static str {
        "description"
    }

    fn default_direction(&self) -> SortDirection {
        SortDirection::Asc
    }
}

fn page_rows(mut rows: Vec<RoleRow>, params: &TableParams) -> AppResult<(u64, Vec<RoleRow>)> {
    let filters = parse_filters(params.filters.as_deref(), ROLE_COLUMNS)?;
    let q_needle = needle(params.q.as_deref())?;
    let (column, direction) =
        parse_sort(&RoleSpec, params.sort_by.as_deref(), params.sort_direction)?;
    rows.retain(|row| table_matches(&RoleSpec, &filters, q_needle.as_deref(), row));
    sort_rows(&RoleSpec, column, direction, &mut rows);
    let page = crate::table_query::TablePage::slice(rows, params.page, params.per_page);
    Ok((page.total, page.items))
}

#[utoipa::path(get, path = "/api/v1/native/roles", tag = "native-directory", operation_id = "native_roles_list", params(TableParams),
    responses((status = 200, body = Page<RoleSummary>)))]
pub(crate) async fn list(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<TableParams>,
) -> AppResult<Json<Page<RoleSummary>>> {
    require_read(&op)?;
    let rows: Vec<RoleRow> = load_roles(&state)
        .await?
        .into_iter()
        .map(|role| RoleRow {
            summary: role.summary(),
        })
        .collect();
    let (total, items) = page_rows(rows, &params)?;
    Ok(Json(Page {
        total,
        items: items.into_iter().map(|row| row.summary).collect(),
    }))
}

#[utoipa::path(get, path = "/api/v1/native/roles/facets", tag = "native-directory", operation_id = "native_roles_facets", params(FacetQuery),
    responses((status = 200, body = TableFacetPage)))]
pub(crate) async fn facets(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<FacetQuery>,
) -> AppResult<Json<TableFacetPage>> {
    require_read(&op)?;
    let column = ROLE_COLUMNS
        .iter()
        .copied()
        .find(|column| *column == params.column)
        .ok_or_else(|| {
            AppError::invalid("table.query", format!("unknown column {:?}", params.column))
        })?;
    let filters = parse_filters(params.filters.as_deref(), ROLE_COLUMNS)?;
    let q_needle = needle(params.q.as_deref())?;
    let option_needle = needle(params.search.as_deref())?;
    let rows: Vec<RoleRow> = load_roles(&state)
        .await?
        .into_iter()
        .map(|role| RoleRow {
            summary: role.summary(),
        })
        .collect();
    let options = search_options(
        facet(&RoleSpec, column, q_needle.as_deref(), &filters, &rows),
        option_needle.as_deref(),
    );
    Ok(Json(facet_page(options, params.page, params.per_page)))
}

#[utoipa::path(get, path = "/api/v1/native/roles/{id}", tag = "native-directory", operation_id = "native_roles_details",
    params(("id" = String, Path)), responses((status = 200, body = RoleDetail), (status = 404)))]
pub(crate) async fn details(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<RoleDetail>> {
    require_read(&op)?;
    Ok(Json(fetch_role(&state, &id).await?.detail()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{Operator, Role};
    use serde_json::json;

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

    #[test]
    fn role_access_is_limited_to_full_server_administrators() {
        for role in [
            Role::Observer,
            Role::Operator,
            Role::MailSupport,
            Role::ServerAdmin,
        ] {
            assert!(require_read(&operator(role)).is_err(), "{role:?}");
        }
        assert!(require_read(&operator(Role::Admin)).is_ok());
    }

    fn role_value() -> Value {
        json!({
            "id": "role-1",
            "@type": "Role",
            "description": "Support",
            "enabledPermissions": { "jmapEmailGet": true, "emailSend": true, "impersonate": true },
            "disabledPermissions": { "jmapEmailDestroy": true },
            "roleIds": { "base": true }
        })
    }

    #[test]
    fn role_projection_is_typed_and_exposes_no_secrets_or_raw_values() {
        let role = project_role(&role_value()).unwrap();
        assert_eq!(role.id, "role-1");
        assert_eq!(role.description, "Support");
        assert_eq!(
            role.enabled,
            BTreeSet::from([
                "emailSend".to_owned(),
                "impersonate".to_owned(),
                "jmapEmailGet".to_owned()
            ])
        );
        assert_eq!(
            role.disabled,
            BTreeSet::from(["jmapEmailDestroy".to_owned()])
        );
        assert_eq!(role.role_ids, BTreeSet::from(["base".to_owned()]));
        let json = serde_json::to_string(&role.detail()).unwrap();
        assert!(!json.contains("secret"));
    }
}
