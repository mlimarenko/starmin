//! Stalwart OAuth clients: typed inventory.
//!
//! Stored client secrets are never requested or returned. Only full Starmin administrators
//! may read clients, which are projected directly from native OAuthClient objects.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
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

/// Deliberately excludes `secret`.
const OAUTH_PROPERTIES: &[&str] = &[
    "clientId",
    "description",
    "contacts",
    "createdAt",
    "expiresAt",
    "redirectUris",
    "postLogoutRedirectUris",
    "scopes",
    "grantTypes",
];
const OAUTH_COLUMNS: &[&str] = &[
    "client_id",
    "description",
    "scopes",
    "grant_types",
    "redirect_uris",
];

pub(super) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/native/oauth-clients", get(list))
        .route("/native/oauth-clients/facets", get(facets))
        .route("/native/oauth-clients/{id}", get(details))
}

#[derive(OpenApi)]
#[openapi(
    paths(list, facets, details),
    components(schemas(
        Page<OAuthClientSummary>,
        OAuthClientSummary,
        OAuthClientDetail,
        OAuthScope,
        OAuthGrantType,
        TableFacetPage,
        TableFacetOption,
    ))
)]
pub(super) struct Api;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum OAuthScope {
    Mail,
    Contacts,
    Calendars,
    Files,
    Full,
    Security,
    Settings,
}

impl OAuthScope {
    fn parse(value: &str) -> AppResult<Self> {
        match value {
            "mail" => Ok(Self::Mail),
            "contacts" => Ok(Self::Contacts),
            "calendars" => Ok(Self::Calendars),
            "files" => Ok(Self::Files),
            "full" => Ok(Self::Full),
            "security" => Ok(Self::Security),
            "settings" => Ok(Self::Settings),
            _ => Err(AppError::upstream(
                "native OAuth client has an unknown scope",
            )),
        }
    }

    fn native(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Contacts => "contacts",
            Self::Calendars => "calendars",
            Self::Files => "files",
            Self::Full => "full",
            Self::Security => "security",
            Self::Settings => "settings",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum OAuthGrantType {
    AuthorizationCode,
    RefreshToken,
    DeviceCode,
}

impl OAuthGrantType {
    fn parse(value: &str) -> AppResult<Self> {
        match value {
            "authorizationCode" => Ok(Self::AuthorizationCode),
            "refreshToken" => Ok(Self::RefreshToken),
            "deviceCode" => Ok(Self::DeviceCode),
            _ => Err(AppError::upstream(
                "native OAuth client has an unknown grant type",
            )),
        }
    }

    fn native(self) -> &'static str {
        match self {
            Self::AuthorizationCode => "authorizationCode",
            Self::RefreshToken => "refreshToken",
            Self::DeviceCode => "deviceCode",
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct OAuthClientSummary {
    pub(crate) id: String,
    pub(crate) client_id: String,
    pub(crate) description: Option<String>,
    pub(crate) scopes: Vec<OAuthScope>,
    pub(crate) grant_types: Vec<OAuthGrantType>,
    pub(crate) redirect_uri_count: u32,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct OAuthClientDetail {
    #[serde(flatten)]
    pub(crate) summary: OAuthClientSummary,
    pub(crate) contacts: Vec<String>,
    pub(crate) redirect_uris: Vec<String>,
    pub(crate) post_logout_redirect_uris: Vec<String>,
    pub(crate) created_at: Option<DateTime<Utc>>,
    pub(crate) expires_at: Option<DateTime<Utc>>,
}

struct OAuthClientRecord {
    id: String,
    client_id: String,
    description: Option<String>,
    contacts: BTreeSet<String>,
    redirect_uris: BTreeSet<String>,
    post_logout_redirect_uris: BTreeSet<String>,
    scopes: BTreeSet<String>,
    grant_types: BTreeSet<String>,
    created_at: Option<DateTime<Utc>>,
    expires_at: Option<DateTime<Utc>>,
}

impl OAuthClientRecord {
    fn summary(&self) -> AppResult<OAuthClientSummary> {
        Ok(OAuthClientSummary {
            id: self.id.clone(),
            client_id: self.client_id.clone(),
            description: self.description.clone(),
            scopes: self
                .scopes
                .iter()
                .map(|scope| OAuthScope::parse(scope))
                .collect::<AppResult<Vec<_>>>()?,
            grant_types: self
                .grant_types
                .iter()
                .map(|grant| OAuthGrantType::parse(grant))
                .collect::<AppResult<Vec<_>>>()?,
            redirect_uri_count: u32::try_from(self.redirect_uris.len()).unwrap_or(u32::MAX),
        })
    }

    fn detail(&self) -> AppResult<OAuthClientDetail> {
        Ok(OAuthClientDetail {
            summary: self.summary()?,
            contacts: self.contacts.iter().cloned().collect(),
            redirect_uris: self.redirect_uris.iter().cloned().collect(),
            post_logout_redirect_uris: self.post_logout_redirect_uris.iter().cloned().collect(),
            created_at: self.created_at,
            expires_at: self.expires_at,
        })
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
        .ok_or_else(|| AppError::upstream(format!("native OAuth client {key} is not an object")))?;
    let mut out = BTreeSet::new();
    for (name, enabled) in map {
        if enabled != &Value::Bool(true) {
            return Err(AppError::upstream(format!(
                "native OAuth client {key} has a non-boolean member"
            )));
        }
        out.insert(name.clone());
    }
    Ok(out)
}

fn optional_date(value: &Value, key: &str) -> AppResult<Option<DateTime<Utc>>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => text
            .parse()
            .map(Some)
            .map_err(|_| AppError::upstream(format!("native OAuth client has an invalid {key}"))),
        Some(_) => Err(AppError::upstream(format!(
            "native OAuth client has an invalid {key}"
        ))),
    }
}

fn project_client(value: &Value) -> AppResult<OAuthClientRecord> {
    Ok(OAuthClientRecord {
        id: super::required_str(value, "id")?.to_owned(),
        client_id: super::required_str(value, "clientId")?.to_owned(),
        description: match value.get("description") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(_) => {
                return Err(AppError::upstream(
                    "native OAuth client has an invalid description",
                ));
            }
        },
        contacts: key_set(value, "contacts")?,
        redirect_uris: key_set(value, "redirectUris")?,
        post_logout_redirect_uris: key_set(value, "postLogoutRedirectUris")?,
        scopes: key_set(value, "scopes")?,
        grant_types: key_set(value, "grantTypes")?,
        created_at: optional_date(value, "createdAt")?,
        expires_at: optional_date(value, "expiresAt")?,
    })
}

async fn load_clients(state: &AdminState) -> AppResult<Vec<OAuthClientRecord>> {
    let values =
        crate::directory::load_all(&state.stalwart, "OAuthClient", OAUTH_PROPERTIES).await?;
    let mut clients = Vec::with_capacity(values.len());
    for value in &values {
        clients.push(project_client(value)?);
    }
    clients.sort_by(|a, b| a.client_id.cmp(&b.client_id).then(a.id.cmp(&b.id)));
    Ok(clients)
}

async fn fetch_client(state: &AdminState, id: &str) -> AppResult<OAuthClientRecord> {
    let raw =
        super::fetch_scoped_object(&state.stalwart, "OAuthClient", id, None, OAUTH_PROPERTIES)
            .await?;
    project_client(&raw)
}

fn require_read(op: &Operator) -> AppResult<()> {
    op.require(Capability::ViewServer)
}

struct ClientRow {
    summary: OAuthClientSummary,
}

struct ClientSpec;

impl TableSpec for ClientSpec {
    type Row = ClientRow;

    fn columns(&self) -> &'static [&'static str] {
        OAUTH_COLUMNS
    }

    fn value(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        Some(match column {
            "client_id" => row.summary.client_id.clone(),
            "description" => row.summary.description.clone().unwrap_or_default(),
            "scopes" => row
                .summary
                .scopes
                .iter()
                .map(|scope| scope.native())
                .collect::<Vec<_>>()
                .join(", "),
            "grant_types" => row
                .summary
                .grant_types
                .iter()
                .map(|grant| grant.native())
                .collect::<Vec<_>>()
                .join(", "),
            "redirect_uris" => row.summary.redirect_uri_count.to_string(),
            _ => return None,
        })
    }

    fn values(&self, row: &Self::Row, column: &'static str) -> Vec<String> {
        if column == "scopes" {
            return crate::table_query::array_cell(
                &row.summary
                    .scopes
                    .iter()
                    .map(|scope| scope.native().to_owned())
                    .collect::<Vec<_>>(),
            );
        }
        if column == "grant_types" {
            return crate::table_query::array_cell(
                &row.summary
                    .grant_types
                    .iter()
                    .map(|grant| grant.native().to_owned())
                    .collect::<Vec<_>>(),
            );
        }
        vec![self.value(row, column).unwrap_or_default()]
    }

    fn search_text(&self, row: &Self::Row, column: &'static str) -> Option<String> {
        self.value(row, column)
            .map(|value| crate::table_query::fold(&value))
    }

    fn sort_value(&self, row: &Self::Row, column: &'static str) -> SortValue {
        match column {
            "redirect_uris" => SortValue::Number(u64::from(row.summary.redirect_uri_count)),
            _ => SortValue::Text(self.value(row, column).unwrap_or_default()),
        }
    }

    fn key(&self, row: &Self::Row) -> String {
        row.summary.id.clone()
    }

    fn default_sort(&self) -> &'static str {
        "client_id"
    }

    fn default_direction(&self) -> SortDirection {
        SortDirection::Asc
    }
}

fn page_rows(mut rows: Vec<ClientRow>, params: &TableParams) -> AppResult<(u64, Vec<ClientRow>)> {
    let filters = parse_filters(params.filters.as_deref(), OAUTH_COLUMNS)?;
    let q_needle = needle(params.q.as_deref())?;
    let (column, direction) = parse_sort(
        &ClientSpec,
        params.sort_by.as_deref(),
        params.sort_direction,
    )?;
    rows.retain(|row| table_matches(&ClientSpec, &filters, q_needle.as_deref(), row));
    sort_rows(&ClientSpec, column, direction, &mut rows);
    let page = crate::table_query::TablePage::slice(rows, params.page, params.per_page);
    Ok((page.total, page.items))
}

#[utoipa::path(get, path = "/api/v1/native/oauth-clients", tag = "native-directory", operation_id = "native_oauth_clients_list",
    params(TableParams), responses((status = 200, body = Page<OAuthClientSummary>)))]
pub(crate) async fn list(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<TableParams>,
) -> AppResult<Json<Page<OAuthClientSummary>>> {
    require_read(&op)?;
    let rows: Vec<ClientRow> = load_clients(&state)
        .await?
        .into_iter()
        .map(|client| client.summary().map(|summary| ClientRow { summary }))
        .collect::<AppResult<Vec<_>>>()?;
    let (total, items) = page_rows(rows, &params)?;
    Ok(Json(Page {
        total,
        items: items.into_iter().map(|row| row.summary).collect(),
    }))
}

#[utoipa::path(get, path = "/api/v1/native/oauth-clients/facets", tag = "native-directory", operation_id = "native_oauth_clients_facets",
    params(FacetQuery), responses((status = 200, body = TableFacetPage)))]
pub(crate) async fn facets(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<FacetQuery>,
) -> AppResult<Json<TableFacetPage>> {
    require_read(&op)?;
    let column = OAUTH_COLUMNS
        .iter()
        .copied()
        .find(|column| *column == params.column)
        .ok_or_else(|| {
            AppError::invalid("table.query", format!("unknown column {:?}", params.column))
        })?;
    let filters = parse_filters(params.filters.as_deref(), OAUTH_COLUMNS)?;
    let q_needle = needle(params.q.as_deref())?;
    let option_needle = needle(params.search.as_deref())?;
    let rows: Vec<ClientRow> = load_clients(&state)
        .await?
        .into_iter()
        .map(|client| client.summary().map(|summary| ClientRow { summary }))
        .collect::<AppResult<Vec<_>>>()?;
    let options = search_options(
        facet(&ClientSpec, column, q_needle.as_deref(), &filters, &rows),
        option_needle.as_deref(),
    );
    Ok(Json(facet_page(options, params.page, params.per_page)))
}

#[utoipa::path(get, path = "/api/v1/native/oauth-clients/{id}", tag = "native-directory", operation_id = "native_oauth_clients_details",
    params(("id" = String, Path)), responses((status = 200, body = OAuthClientDetail), (status = 404)))]
pub(crate) async fn details(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Path(id): Path<String>,
) -> AppResult<Json<OAuthClientDetail>> {
    require_read(&op)?;
    Ok(Json(fetch_client(&state, &id).await?.detail()?))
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
    fn oauth_client_access_is_limited_to_full_server_administrators() {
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

    fn client_value() -> Value {
        json!({
            "id": "client-1",
            "@type": "OAuthClient",
            "clientId": "web-client",
            "description": "Web client",
            "contacts": { "admin@example.org": true },
            "createdAt": "2026-01-02T03:04:05Z",
            "expiresAt": null,
            "redirectUris": { "https://app.example.org/callback": true },
            "postLogoutRedirectUris": { "https://app.example.org/logout": true },
            "scopes": { "mail": true, "contacts": true },
            "grantTypes": { "authorizationCode": true, "refreshToken": true },
            "secret": "PRIVATE_SENTINEL",
        })
    }

    #[test]
    fn client_projection_is_typed_and_never_exposes_the_stored_secret() {
        let client = project_client(&client_value()).unwrap();
        assert_eq!(client.client_id, "web-client");
        assert_eq!(
            client.scopes,
            BTreeSet::from(["mail".to_owned(), "contacts".to_owned()])
        );
        assert_eq!(
            client.grant_types,
            BTreeSet::from(["authorizationCode".to_owned(), "refreshToken".to_owned()])
        );
        let json = serde_json::to_string(&client.detail().unwrap()).unwrap();
        assert!(!json.contains("PRIVATE_SENTINEL"));
        assert!(!json.contains("\"secret\""));
    }
}
