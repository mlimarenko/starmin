//! Audit-log table routes: globally searched, filtered, sorted and paginated in SQL.
//!
//! The directory and the queue read bounded Stalwart objects and filter them in memory, but the
//! audit log is a database table that grows without bound: the list route pages in SQL, and the
//! facet route counts groups in SQL. The dynamic statement is assembled from a fixed per-column
//! expression table and every caller value binds as a parameter, so no request text — including
//! a column name — ever reaches the statement.

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::{PgPool, Postgres, QueryBuilder};
use utoipa::{OpenApi, ToSchema};

use crate::app::AdminState;
use crate::auth::{Capability, Operator};
use crate::error::{AppError, AppResult};
use crate::page::Page;
use crate::table_query::{
    FacetQuery, Filters, MAX_FACET_PER_PAGE, SortDirection, TableFacetOption, TableFacetPage,
    TableParams, parse_filters,
};

pub(crate) fn router() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/audit", get(list))
        .route("/audit/facets", get(audit_facets))
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub(crate) struct AuditEntry {
    pub(crate) id: i64,
    pub(crate) at: DateTime<Utc>,
    pub(crate) actor: String,
    pub(crate) actor_name: String,
    pub(crate) action: String,
    pub(crate) target: String,
    pub(crate) details: Value,
    pub(crate) outcome: String,
    pub(crate) error: Option<String>,
    pub(crate) client_ip: Option<String>,
}

/// Columns the audit table may filter, sort and facet on, frontend name → SQL expression.
///
/// `actor` is the operator's display name, falling back to the login when the name is blank.
/// `details` and `id` are not table cells and stay out of the allowlist.
const COLUMNS: &[(&str, &str)] = &[
    ("at", "at"),
    ("actor", "COALESCE(NULLIF(actor_name, ''), actor)"),
    ("action", "action"),
    ("target", "target"),
    ("outcome", "outcome"),
];

/// Names a column only through the allowlist; anything else is a stable client error.
fn column_sql(column: &str) -> AppResult<&'static str> {
    let found = COLUMNS.iter().find(|(name, _)| *name == column);
    match found {
        Some((_, expression)) => Ok(*expression),
        None => Err(AppError::invalid(
            "table.query",
            format!("unknown column {column:?}"),
        )),
    }
}

/// Resolve a request column name to its canonical `'static` allowlist name.
fn column_name(column: &str) -> AppResult<&'static str> {
    COLUMNS
        .iter()
        .find(|(name, _)| *name == column)
        .map(|(name, _)| *name)
        .ok_or_else(|| AppError::invalid("table.query", format!("unknown column {column:?}")))
}

/// Search and facet values are strings; timestamp ordering remains native PostgreSQL ordering.
fn column_text_sql(column: &str) -> AppResult<&'static str> {
    if column == "at" {
        Ok("to_char(at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')")
    } else {
        column_sql(column)
    }
}

fn column_names() -> Vec<&'static str> {
    COLUMNS.iter().map(|(name, _)| *name).collect()
}

/// Escape `%`, `_` and the escape character so a needle matches literally.
fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Append the WHERE conditions for `q` and `filters`.
///
/// `q` is one OR over every allowlisted expression; each filtered column is one OR over its
/// accepted values, and the empty string stands for the absent value (never `false` or `0`),
/// which is what `COALESCE(expr, '')` compares.
fn push_where(builder: &mut QueryBuilder<Postgres>, filters: &Filters, needle: Option<&str>) {
    builder.push(" WHERE TRUE");
    if let Some(needle) = needle {
        let pattern = format!("%{}%", escape_like(needle));
        builder.push(" AND (");
        for (index, (column, _)) in COLUMNS.iter().enumerate() {
            if index > 0 {
                builder.push(" OR ");
            }
            let expression = column_text_sql(column).expect("allowlisted search column");
            builder.push(format!("{expression} ILIKE "));
            builder.push_bind(pattern.clone()).push(" ESCAPE '\\'");
        }
        builder.push(")");
    }
    for (column, values) in filters.by_column() {
        // `parse_filters` drops empty arrays, so a filtered column never carries zero values.
        // Guarding here keeps the statement valid even if a future caller builds `Filters`
        // another way: an empty value set is no filter, never `IN ()`.
        if values.is_empty() {
            continue;
        }
        let expression = column_text_sql(column).expect("validated filter column");
        builder.push(" AND COALESCE(");
        builder.push(expression);
        builder.push(", '') IN (");
        let mut separated = builder.separated(", ");
        for value in values {
            separated.push_bind(value.clone());
        }
        separated.push_unseparated(")");
    }
}

/// Append `ORDER BY <column> <direction> NULLS LAST, id DESC`; the id keeps paging stable.
fn push_order(builder: &mut QueryBuilder<Postgres>, column: &str, direction: SortDirection) {
    builder.push(" ORDER BY ");
    builder.push(column_sql(column).expect("validated sort column"));
    builder.push(match direction {
        SortDirection::Asc => " ASC",
        SortDirection::Desc => " DESC",
    });
    builder.push(" NULLS LAST, id DESC");
}

#[derive(OpenApi)]
#[openapi(
    paths(list, audit_facets),
    components(schemas(Page<AuditEntry>, TableFacetPage, TableFacetOption))
)]
pub(crate) struct Api;

/// Audit log, newest first.
#[utoipa::path(get, path = "/api/v1/audit", tag = "audit", operation_id = "audit_list", params(TableParams),
    responses((status = 200, body = Page<AuditEntry>)))]
pub(crate) async fn list(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<TableParams>,
) -> AppResult<Json<Page<AuditEntry>>> {
    op.require(Capability::ViewAudit)?;
    Ok(Json(query(&state.db, &params).await?))
}

/// Bind the validated request into SQL and read one page.
async fn query(db: &PgPool, params: &TableParams) -> AppResult<Page<AuditEntry>> {
    let columns = column_names();
    let filters = parse_filters(params.filters.as_deref(), &columns)?;
    let needle = crate::table_query::needle(params.q.as_deref())?;
    let column = match params.sort_by.as_deref() {
        Some(name) => column_name(name)?,
        None => "at",
    };
    let direction = params
        .sort_direction
        .unwrap_or(if params.sort_by.is_some() {
            SortDirection::Asc
        } else {
            SortDirection::Desc
        });
    let per_page = params.per_page.clamp(1, 200);
    let offset = i64::from(params.page) * i64::from(per_page);

    let mut count = QueryBuilder::new("SELECT count(*) FROM audit_log");
    push_where(&mut count, &filters, needle.as_deref());
    let total: i64 = count.build_query_scalar().fetch_one(db).await?;

    let mut select = QueryBuilder::new(
        "SELECT id, at, actor, actor_name, action, target, details, outcome, error, client_ip \
         FROM audit_log",
    );
    push_where(&mut select, &filters, needle.as_deref());
    push_order(&mut select, column, direction);
    select.push(" LIMIT ");
    select.push_bind(i64::from(per_page));
    select.push(" OFFSET ");
    select.push_bind(offset);
    let items: Vec<AuditEntry> = select.build_query_as().fetch_all(db).await?;

    Ok(Page {
        total: u64::try_from(total).unwrap_or(0),
        items,
    })
}

/// Distinct values of one audit column with their counts.
#[utoipa::path(get, path = "/api/v1/audit/facets", tag = "audit", params(FacetQuery),
    responses((status = 200, body = TableFacetPage)))]
pub(crate) async fn audit_facets(
    State(state): State<Arc<AdminState>>,
    op: Operator,
    Query(params): Query<FacetQuery>,
) -> AppResult<Json<TableFacetPage>> {
    op.require(Capability::ViewAudit)?;
    Ok(Json(facet_query(&state.db, &params).await?))
}

/// Group one column in SQL and page the resulting options.
///
/// The groups are counted, ordered and paged in PostgreSQL: only the requested slice is read,
/// so a log with many distinct values never loads every group into memory. The total is the
/// number of distinct option values after the option `search`, and the page is bounded by
/// [`crate::table_query::MAX_FACET_PER_PAGE`].
async fn facet_query(db: &PgPool, params: &FacetQuery) -> AppResult<TableFacetPage> {
    let column = column_name(&params.column)?;
    let expression = column_text_sql(column)?;
    let columns = column_names();
    let mut filters = parse_filters(params.filters.as_deref(), &columns)?;
    // The facet never obeys its own column's filter: it offers every option still reachable.
    filters.remove(column);
    let needle = crate::table_query::needle(params.q.as_deref())?;
    let search = crate::table_query::needle(params.search.as_deref())?;

    // Distinct options after the option search, counted in SQL.
    let mut count = QueryBuilder::new("SELECT count(DISTINCT COALESCE(");
    count.push(expression);
    count.push(", '')) FROM audit_log");
    push_where(&mut count, &filters, needle.as_deref());
    push_option_search(&mut count, expression, search.as_deref());
    let total: i64 = count.build_query_scalar().fetch_one(db).await?;

    let per_page = params.per_page.clamp(1, MAX_FACET_PER_PAGE);
    // `u32 * u32` cannot overflow `i64`; the per-page clamp keeps 100 as the largest factor.
    let offset = i64::from(params.page) * i64::from(per_page);

    let mut page = QueryBuilder::new("SELECT COALESCE(");
    page.push(expression);
    page.push(", '') AS value, count(*) AS count FROM audit_log");
    push_where(&mut page, &filters, needle.as_deref());
    push_option_search(&mut page, expression, search.as_deref());
    page.push(" GROUP BY 1 ORDER BY value ASC LIMIT ");
    page.push_bind(i64::from(per_page));
    page.push(" OFFSET ");
    page.push_bind(offset);
    let rows: Vec<(String, i64)> = page.build_query_as().fetch_all(db).await?;
    let items = rows
        .into_iter()
        .map(|(value, count)| TableFacetOption {
            value,
            count: u64::try_from(count).unwrap_or(0),
        })
        .collect();
    Ok(TableFacetPage {
        total: u64::try_from(total).unwrap_or(0),
        items,
    })
}

/// Restrict a facet to options whose value contains the case-folded `search` needle.
fn push_option_search(
    builder: &mut QueryBuilder<Postgres>,
    expression: &str,
    search: Option<&str>,
) {
    if let Some(search) = search {
        let pattern = format!("%{}%", escape_like(search));
        builder.push(format!(" AND COALESCE({expression}, '') ILIKE "));
        builder.push_bind(pattern).push(" ESCAPE '\\'");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_columns_are_rejected_for_every_operation() {
        for name in ["details", "id", "actor; DROP TABLE audit_log", "DROP"] {
            assert_eq!(
                column_sql(name).unwrap_err().code(),
                "table.query",
                "{name}"
            );
        }
    }

    #[test]
    fn every_allowlisted_column_maps_to_a_fixed_expression() {
        for (name, expression) in COLUMNS {
            assert_eq!(column_sql(name).unwrap(), *expression);
            assert!(!expression.contains(';'));
        }
    }

    #[test]
    fn actor_expression_falls_back_from_a_blank_name_to_the_login() {
        let (_, actor) = COLUMNS.iter().find(|(name, _)| *name == "actor").unwrap();
        assert_eq!(*actor, "COALESCE(NULLIF(actor_name, ''), actor)");
    }

    /// The SQL path must be exercised against a real PostgreSQL: filtering, typed sorting,
    /// facets and the injection guard all live in SQL, not in Rust. These tests fail (not skip)
    /// when `STARMIN_TEST_REQUIRE_DB=1`.
    mod database_tests {
        use super::*;
        use crate::scratch;

        async fn seed(db: &PgPool, scope: &str) {
            for index in 0..12 {
                sqlx::query("INSERT INTO audit_log (actor, actor_name, action, target, outcome) VALUES ($1,$2,$3,$4,$5)")
                    .bind(format!("{scope}.actor"))
                    .bind(if index == 0 { String::new() } else { format!("{scope} operator {}", index % 2) })
                    .bind(format!("{scope}.{}", if index % 2 == 0 { "create" } else { "update" }))
                    .bind(format!("{scope}-{index}@example.org"))
                    .bind(if index % 2 == 0 { "ok" } else { "error" })
                    .execute(db).await.unwrap();
            }
        }
        async fn cleanup(db: &PgPool, scope: &str) {
            sqlx::query("DELETE FROM audit_log WHERE actor = $1")
                .bind(format!("{scope}.actor"))
                .execute(db)
                .await
                .unwrap();
        }
        fn params(scope: &str) -> TableParams {
            TableParams {
                q: Some(scope.to_owned()),
                sort_by: None,
                sort_direction: None,
                filters: None,
                page: 0,
                per_page: 5,
            }
        }
        fn facets(scope: &str, column: &str) -> FacetQuery {
            FacetQuery {
                column: column.to_owned(),
                q: Some(scope.to_owned()),
                filters: None,
                search: None,
                page: 0,
                per_page: 50,
            }
        }
        /// `filters` JSON for one column with one accepted value; `json!` cannot take a
        /// computed key, so the object is built by hand.
        fn one_filter(column: &str, value: &str) -> String {
            let mut map = serde_json::Map::new();
            map.insert(column.to_owned(), serde_json::json!([value]));
            serde_json::Value::Object(map).to_string()
        }
        #[tokio::test]
        async fn global_search_filters_and_pagination_are_executed_in_sql() {
            let db = match scratch::pool().await {
                Ok(db) => db,
                Err(skip) => return skip.skip("audit SQL query"),
            };
            let scope = scratch::scope("audit-list");
            seed(&db, &scope).await;
            let mut p = params(&scope);
            let page = query(&db, &p).await.unwrap();
            assert_eq!(page.total, 12);
            assert_eq!(page.items.len(), 5);
            p.filters = Some(one_filter("actor", &format!("{scope}.actor")));
            assert_eq!(query(&db, &p).await.unwrap().total, 1);
            p.filters = Some(
                serde_json::json!({"outcome": ["ok"], "action": [format!("{scope}.update")]})
                    .to_string(),
            );
            assert_eq!(query(&db, &p).await.unwrap().total, 0);
            p.filters = Some(r#"{"outcome":[]}"#.to_owned());
            assert_eq!(query(&db, &p).await.unwrap().total, 12);
            cleanup(&db, &scope).await;
        }
        #[tokio::test]
        async fn every_facet_column_round_trips_through_its_filter_including_timestamps() {
            let db = match scratch::pool().await {
                Ok(db) => db,
                Err(skip) => return skip.skip("audit SQL facets"),
            };
            let scope = scratch::scope("audit-facets");
            seed(&db, &scope).await;
            for (column, _) in COLUMNS {
                let all = facet_query(&db, &facets(&scope, column)).await.unwrap();
                assert!(!all.items.is_empty(), "{column}");
                assert_eq!(all.items.iter().map(|item| item.count).sum::<u64>(), 12);
                let option = &all.items[0];
                if *column == "at" {
                    assert!(DateTime::parse_from_rfc3339(&option.value).is_ok());
                }
                let mut p = params(&scope);
                p.filters = Some(one_filter(column, &option.value));
                assert_eq!(
                    query(&db, &p).await.unwrap().total,
                    option.count,
                    "{column}"
                );
                let mut f = facets(&scope, column);
                f.filters = p.filters;
                f.per_page = 1;
                let first = facet_query(&db, &f).await.unwrap();
                assert_eq!(first.total, all.total, "own filter excluded for {column}");
                assert_eq!(first.items.len(), 1);
                if all.total > 1 {
                    f.page = 1;
                    assert_eq!(facet_query(&db, &f).await.unwrap().items.len(), 1);
                }
            }
            cleanup(&db, &scope).await;
        }
        #[tokio::test]
        async fn unallowlisted_query_values_are_rejected_before_sql() {
            let db = match scratch::pool().await {
                Ok(db) => db,
                Err(skip) => return skip.skip("audit query validation"),
            };
            let mut p = params("invalid");
            p.sort_by = Some("actor; DROP TABLE audit_log".to_owned());
            assert_eq!(query(&db, &p).await.unwrap_err().code(), "table.query");
            p.sort_by = None;
            p.filters = Some(r#"{"id":["1"]}"#.to_owned());
            assert_eq!(query(&db, &p).await.unwrap_err().code(), "table.query");
            let f = facets("invalid", "details");
            assert_eq!(
                facet_query(&db, &f).await.unwrap_err().code(),
                "table.query"
            );
        }

        /// Sorting keeps native PostgreSQL order for `at` (a real timestamp), and the facet
        /// pages in SQL with a bounded slice while `total` still counts every distinct option.
        #[tokio::test]
        async fn date_order_is_native_and_the_facet_page_is_sql_bounded() {
            let db = match scratch::pool().await {
                Ok(db) => db,
                Err(skip) => return skip.skip("audit SQL ordering"),
            };
            let scope = scratch::scope("audit-order");
            seed(&db, &scope).await;

            // Newest first by default; explicit `sort_by=at` without a direction is ascending.
            let page = query(&db, &params(&scope)).await.unwrap();
            let descending = page.items.windows(2).all(|w| w[0].at >= w[1].at);
            assert!(descending, "default order is newest first");
            let mut asc = params(&scope);
            asc.sort_by = Some("at".to_owned());
            asc.per_page = 12;
            let ascending = query(&db, &asc).await.unwrap();
            assert!(
                ascending.items.windows(2).all(|w| w[0].at <= w[1].at),
                "explicit sort_by without a direction is ascending"
            );

            // The facet returns exactly one SQL page (per_page options), never every group.
            let mut f = facets(&scope, "at");
            f.per_page = 3;
            let paged = facet_query(&db, &f).await.unwrap();
            assert_eq!(paged.items.len(), 3, "bounded SQL slice");
            assert_eq!(paged.total, 12, "total still counts every distinct option");
            f.page = 1;
            assert_eq!(facet_query(&db, &f).await.unwrap().items.len(), 3);
            // per_page is clamped to the 100 ceiling.
            f.page = 0;
            f.per_page = 1000;
            assert!(facet_query(&db, &f).await.unwrap().items.len() <= 100);
            cleanup(&db, &scope).await;
        }
    }
}
