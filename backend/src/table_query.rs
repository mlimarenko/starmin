//! Shared table query: global search, per-column filters, typed sorting and facet values.
//!
//! Every list section (accounts, mailing lists, delivery queue, audit log) exposes the same
//! query surface: `q` is a case-folded needle searched across every data column, `filters` is a
//! JSON object mapping a column to the values kept for it, `sort_by`/`sort_direction` order the
//! whole matched set, and the facet routes return the distinct values of one column together
//! with their counts. The rules live here once so no section repeats them.
//!
//! Column names are matched against the section's allowlist and never reach SQL or any other
//! interpreter as text: a caller may only name a column the section registered, which is what
//! keeps the dynamic audit query free of injection.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::{IntoParams, ToSchema};

use crate::error::{AppError, AppResult};

/// Longest accepted `q`/`search` needle, in bytes.
pub(crate) const MAX_NEEDLE: usize = 1024;
/// Longest accepted single filter value, in bytes.
pub(crate) const MAX_FILTER_VALUE: usize = 1024;
/// Most accepted values for one filtered column.
pub(crate) const MAX_FILTER_VALUES: usize = 100;
/// Largest accepted encoded `filters` object, in bytes.
pub(crate) const MAX_FILTERS_BYTES: usize = 16 * 1024;
/// Default facet page size.
pub(crate) const DEFAULT_FACET_PER_PAGE: u32 = 50;
/// Facet per-page ceiling.
pub(crate) const MAX_FACET_PER_PAGE: u32 = 100;

/// Which end of a sorted column comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SortDirection {
    Asc,
    Desc,
}

/// The canonical table query parameters shared by the list routes.
///
/// `filters` is carried as the raw JSON object text so a malformed value is rejected by the
/// section with a stable error code rather than by the query-string parser.
#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct TableParams {
    /// Case-folded needle searched across every column the table shows.
    pub(crate) q: Option<String>,
    /// Column to order by; defaults to the section's natural column.
    pub(crate) sort_by: Option<String>,
    /// Order of the sorted column; defaults to ascending.
    pub(crate) sort_direction: Option<SortDirection>,
    /// JSON object mapping a column to the string values kept for it.
    pub(crate) filters: Option<String>,
    #[serde(default)]
    pub(crate) page: u32,
    #[serde(default = "crate::page::default_per_page")]
    pub(crate) per_page: u32,
}

/// The facet query parameters.
#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct FacetQuery {
    /// Column whose distinct values are counted; one of the section's allowlist.
    pub(crate) column: String,
    /// Case-folded needle searched across every column, as in the list route.
    pub(crate) q: Option<String>,
    /// JSON object mapping a column to the string values kept for it.
    pub(crate) filters: Option<String>,
    /// Case-folded needle applied to the option values themselves.
    pub(crate) search: Option<String>,
    #[serde(default)]
    pub(crate) page: u32,
    #[serde(default = "default_facet_per_page")]
    pub(crate) per_page: u32,
}

fn default_facet_per_page() -> u32 {
    DEFAULT_FACET_PER_PAGE
}

/// One distinct value of a facet column and how many rows carry it.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct TableFacetOption {
    pub(crate) value: String,
    pub(crate) count: u64,
}

/// A page of facet values.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct TableFacetPage {
    /// Number of distinct option values after searching them.
    pub(crate) total: u64,
    pub(crate) items: Vec<TableFacetOption>,
}

/// Filters resolved against a section allowlist, ready to test row values.
#[derive(Debug, Clone)]
pub(crate) struct Filters {
    by_column: BTreeMap<&'static str, Vec<String>>,
}

impl Filters {
    /// Every filtered column with its accepted values, ordered by column name.
    pub(crate) fn by_column(&self) -> impl Iterator<Item = (&'static str, &[String])> {
        self.by_column
            .iter()
            .map(|(column, values)| (*column, values.as_slice()))
    }

    /// Drop one column's filter, e.g. the facet's own column.
    pub(crate) fn remove(&mut self, column: &'static str) {
        self.by_column.remove(column);
    }
}

/// Search, filter, sort and facet behaviour of one table section.
pub(crate) trait TableSpec {
    /// The row the table is built from: a Stalwart object, or an audit row.
    type Row;

    /// Columns that may be filtered, sorted and faceted; also the columns `q` searches.
    fn columns(&self) -> &'static [&'static str];

    /// Filter and facet value of a column, or `None` when the column is unknown.
    ///
    /// This is the display/search text: an array-valued cell returns its joined text.
    fn value(&self, row: &Self::Row, column: &'static str) -> Option<String>;

    /// Every filterable value of a column, one per cell element.
    ///
    /// A scalar column has one value — the cell's text, or `""` when it is absent. An
    /// array-valued column returns one entry per element (aliases, recipients), so a filter
    /// value matches a *single* address exactly and a facet counts each address once; an empty
    /// array returns `[""]`, the absent value. The default covers every scalar column.
    fn values(&self, row: &Self::Row, column: &'static str) -> Vec<String> {
        vec![self.value(row, column).unwrap_or_default()]
    }

    /// Case-folded text `q` searches in this column, or `None` when the column is hidden.
    fn search_text(&self, row: &Self::Row, column: &'static str) -> Option<String>;

    /// Value ordered by `sort_by` before the tie-breaker.
    fn sort_value(&self, row: &Self::Row, column: &'static str) -> SortValue;

    /// Stable identity used to break equal sort values.
    fn key(&self, row: &Self::Row) -> String;

    /// Column used when the request names none.
    fn default_sort(&self) -> &'static str;

    /// Direction used when the request names none.
    fn default_direction(&self) -> SortDirection;
}

fn unknown_column(column: &str) -> AppError {
    AppError::invalid("table.query", format!("unknown column {column:?}"))
}

/// Case-fold `text` for searching: trim and Unicode lowercase.
pub(crate) fn fold(text: &str) -> String {
    text.trim().to_lowercase()
}

/// One entry per element of an array cell, or `[""]` when it is empty.
///
/// Vectors are already lowercase addresses. A filter value then matches a *single* address by
/// exact equality, and a facet counts each address once; the empty list is the absent value, so
/// `""` selects rows without any alias or recipient.
pub(crate) fn array_cell(values: &[String]) -> Vec<String> {
    if values.is_empty() {
        vec![String::new()]
    } else {
        values.to_vec()
    }
}

/// Sort value of an array cell: its deterministic minimum address, lowercase, or absent.
///
/// The minimum is independent of the order the underlying map happened to produce, and lowercase
/// matches the scalar text order so emails sort consistently.
pub(crate) fn array_sort_value(values: &[String]) -> SortValue {
    match values.iter().min() {
        Some(address) => SortValue::Text(address.to_lowercase()),
        None => SortValue::Absent,
    }
}

/// Case-fold `needle`, or `None` for a blank one.
pub(crate) fn needle(raw: Option<&str>) -> AppResult<Option<String>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.len() > MAX_NEEDLE {
        return Err(AppError::invalid(
            "table.query",
            format!("q must be at most {MAX_NEEDLE} bytes"),
        ));
    }
    let folded = fold(raw);
    Ok((!folded.is_empty()).then_some(folded))
}

/// Parse and validate the encoded `filters` object against `columns`.
pub(crate) fn parse_filters(raw: Option<&str>, columns: &[&'static str]) -> AppResult<Filters> {
    let mut by_column: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let Some(raw) = raw else {
        return Ok(Filters { by_column });
    };
    if raw.len() > MAX_FILTERS_BYTES {
        return Err(AppError::invalid(
            "table.query",
            format!("filters must be at most {MAX_FILTERS_BYTES} bytes"),
        ));
    }
    let parsed: Map<String, Value> = serde_json::from_str(raw).map_err(|e| {
        AppError::invalid(
            "table.query",
            format!("filters must be a JSON object of column -> string[]: {e}"),
        )
    })?;
    for (name, values) in parsed {
        let Some(column) = columns.iter().copied().find(|c| *c == name) else {
            return Err(unknown_column(&name));
        };
        let values = values.as_array().ok_or_else(|| {
            AppError::invalid(
                "table.query",
                format!("filter {name:?} must be an array of strings"),
            )
        })?;
        if values.len() > MAX_FILTER_VALUES {
            return Err(AppError::invalid(
                "table.query",
                format!("filter {name:?} accepts at most {MAX_FILTER_VALUES} values"),
            ));
        }
        let mut kept = Vec::with_capacity(values.len());
        for value in values {
            let value = value.as_str().ok_or_else(|| {
                AppError::invalid(
                    "table.query",
                    format!("filter {name:?} must be an array of strings"),
                )
            })?;
            if value.len() > MAX_FILTER_VALUE {
                return Err(AppError::invalid(
                    "table.query",
                    format!("a {name:?} filter value must be at most {MAX_FILTER_VALUE} bytes"),
                ));
            }
            kept.push(value.to_owned());
        }
        // An empty array is the canonical "no filter on this column" (a cleared checkbox set),
        // not a filter that matches nothing: dropping it here keeps every consumer — the
        // in-memory `matches`/`facet` and the audit SQL `IN` — free of a special case.
        if !kept.is_empty() {
            by_column.insert(column, kept);
        }
    }
    Ok(Filters { by_column })
}

/// Resolve `sort_by`/`sort_direction` against `columns`.
pub(crate) fn parse_sort<S: TableSpec>(
    spec: &S,
    sort_by: Option<&str>,
    direction: Option<SortDirection>,
) -> AppResult<(&'static str, SortDirection)> {
    let column = match sort_by {
        Some(name) => spec
            .columns()
            .iter()
            .copied()
            .find(|c| *c == name)
            .ok_or_else(|| unknown_column(name))?,
        None => spec.default_sort(),
    };
    Ok((
        column,
        direction.unwrap_or_else(|| {
            if sort_by.is_some() {
                SortDirection::Asc
            } else {
                spec.default_direction()
            }
        }),
    ))
}

/// True when a row contains `needle` in any column the table shows.
pub(crate) fn search_hit<S: TableSpec>(spec: &S, needle: &str, row: &S::Row) -> bool {
    spec.columns().iter().any(|column| {
        spec.search_text(row, column)
            .is_some_and(|text| text.contains(needle))
    })
}

/// True when a row carries one of the accepted values of one filtered column.
///
/// A cell is *absent* when its [`TableSpec::values`] is empty or the single empty string — the
/// specs render an absent description, alias list or timestamp as `""`. The empty accepted value
/// therefore means "rows whose cell is absent", never a `false` or a `0`, which are the distinct
/// strings `"false"`/`"0"`. Values compare by exact raw equality, the same rule the local UI
/// dataset uses.
fn column_hit<S: TableSpec>(
    spec: &S,
    column: &'static str,
    values: &[String],
    row: &S::Row,
) -> bool {
    let cell = spec.values(row, column);
    values
        .iter()
        .any(|wanted| cell.iter().any(|value| value == wanted))
}

/// True when a row matches the global needle and every column filter.
pub(crate) fn matches<S: TableSpec>(
    spec: &S,
    filters: &Filters,
    needle: Option<&str>,
    row: &S::Row,
) -> bool {
    if let Some(needle) = needle
        && !search_hit(spec, needle, row)
    {
        return false;
    }
    filters
        .by_column
        .iter()
        .all(|(column, values)| column_hit(spec, column, values, row))
}

/// A value ordered by a typed comparator, so dates and numbers sort numerically.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SortValue {
    /// Sorts after every present value in both directions.
    Absent,
    Number(u64),
    /// Exact fraction with a nonzero denominator; avoids rounded percentage comparisons.
    Ratio(u64, u64),
    Date(String),
    Text(String),
}

fn compare_values(a: &SortValue, b: &SortValue) -> Ordering {
    match (a, b) {
        (SortValue::Number(a), SortValue::Number(b)) => a.cmp(b),
        (SortValue::Ratio(a_used, a_quota), SortValue::Ratio(b_used, b_quota)) => {
            (u128::from(*a_used) * u128::from(*b_quota))
                .cmp(&(u128::from(*b_used) * u128::from(*a_quota)))
        }
        // Dates are canonical RFC 3339 strings, so their lexical order is chronological.
        (SortValue::Date(a) | SortValue::Text(a), SortValue::Date(b) | SortValue::Text(b)) => {
            a.cmp(b)
        }
        // Mixed representations cannot be ordered relative to one another.
        _ => Ordering::Equal,
    }
}

/// Order matched rows by `column` and `direction`; equal values keep a stable id order.
///
/// `nulls last` holds in both directions: an absent value is appended after every present one,
/// whether the column is ascending or descending.
pub(crate) fn sort_rows<S: TableSpec>(
    spec: &S,
    column: &'static str,
    direction: SortDirection,
    rows: &mut [S::Row],
) {
    rows.sort_by(|a, b| {
        let (a_value, b_value) = (spec.sort_value(a, column), spec.sort_value(b, column));
        // Absent values sink to the end in both directions, so the null rule is decided before
        // the direction is applied and is never reversed with it.
        let nulls = match (&a_value, &b_value) {
            (SortValue::Absent, SortValue::Absent) => Ordering::Equal,
            (SortValue::Absent, _) => Ordering::Greater,
            (_, SortValue::Absent) => Ordering::Less,
            _ => {
                let order = compare_values(&a_value, &b_value);
                match direction {
                    SortDirection::Asc => order,
                    SortDirection::Desc => order.reverse(),
                }
            }
        };
        nulls.then_with(|| spec.key(a).cmp(&spec.key(b)))
    });
}

/// Count the distinct values of one column after the global needle and the other filters.
///
/// The column's own filter is deliberately not applied: a facet shows every option the operator
/// could still choose, narrowed only by `q` and the filters on other columns. Each row
/// contributes each of its [`TableSpec::values`] once, so an array cell counts every address and
/// a repeated address is not counted twice.
pub(crate) fn facet<S: TableSpec>(
    spec: &S,
    column: &'static str,
    needle: Option<&str>,
    filters: &Filters,
    rows: &[S::Row],
) -> Vec<TableFacetOption> {
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    for row in rows {
        if let Some(needle) = needle
            && !search_hit(spec, needle, row)
        {
            continue;
        }
        let passes_others = filters
            .by_column
            .iter()
            .filter(|(name, _)| **name != column)
            .all(|(name, values)| column_hit(spec, name, values, row));
        if !passes_others {
            continue;
        }
        // One row contributes each distinct value once: the per-row set removes duplicates.
        let cell: BTreeSet<String> = spec.values(row, column).into_iter().collect();
        for value in cell {
            *counts.entry(value).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .map(|(value, count)| TableFacetOption { value, count })
        .collect()
}

/// Keep only the options whose value contains the case-folded `search` needle.
pub(crate) fn search_options(
    options: Vec<TableFacetOption>,
    search: Option<&str>,
) -> Vec<TableFacetOption> {
    match search {
        None => options,
        Some(search) => options
            .into_iter()
            .filter(|option| crate::table_query::fold(&option.value).contains(search))
            .collect(),
    }
}

/// A page of rows: total matched, then the requested slice.
pub(crate) struct TablePage<T> {
    pub(crate) total: u64,
    pub(crate) items: Vec<T>,
}

impl<T> TablePage<T> {
    /// Take `page`/`per_page` out of an already sorted matched set.
    pub(crate) fn slice(rows: Vec<T>, page: u32, per_page: u32) -> Self {
        let total = rows.len() as u64;
        let per_page = usize::try_from(per_page.clamp(1, 500)).unwrap_or(500);
        let offset = usize::try_from(page)
            .unwrap_or(usize::MAX)
            .saturating_mul(per_page);
        let items = rows.into_iter().skip(offset).take(per_page).collect();
        Self { total, items }
    }
}

/// Page the options of one facet: `total` counts every option, `items` the requested slice.
pub(crate) fn facet_page(
    options: Vec<TableFacetOption>,
    page: u32,
    per_page: u32,
) -> TableFacetPage {
    let total = options.len() as u64;
    let per_page = usize::try_from(per_page.clamp(1, MAX_FACET_PER_PAGE)).unwrap_or(usize::MAX);
    let offset = usize::try_from(page)
        .unwrap_or(usize::MAX)
        .saturating_mul(per_page);
    let items = options.into_iter().skip(offset).take(per_page).collect();
    TableFacetPage { total, items }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct Row {
        email: String,
        size: u64,
        at: Option<String>,
    }

    struct Spec;

    const COLUMNS: &[&str] = &["email", "size", "at"];

    impl TableSpec for Spec {
        type Row = Row;

        fn columns(&self) -> &'static [&'static str] {
            COLUMNS
        }

        fn value(&self, row: &Self::Row, column: &'static str) -> Option<String> {
            match column {
                "email" => Some(row.email.clone()),
                "size" => Some(row.size.to_string()),
                "at" => row.at.clone(),
                _ => None,
            }
        }

        fn search_text(&self, row: &Self::Row, column: &'static str) -> Option<String> {
            self.value(row, column)
        }

        fn sort_value(&self, row: &Self::Row, column: &'static str) -> SortValue {
            match column {
                "size" => SortValue::Number(row.size),
                "at" => row.at.clone().map_or(SortValue::Absent, SortValue::Date),
                _ => SortValue::Text(row.email.clone()),
            }
        }

        fn key(&self, row: &Self::Row) -> String {
            row.email.clone()
        }

        fn default_sort(&self) -> &'static str {
            "email"
        }

        fn default_direction(&self) -> SortDirection {
            SortDirection::Asc
        }
    }

    fn rows() -> Vec<Row> {
        vec![
            Row {
                email: "b@example.org".into(),
                size: 2,
                at: None,
            },
            Row {
                email: "a@example.org".into(),
                size: 10,
                at: Some("2024-05-02T00:00:00+00:00".into()),
            },
            Row {
                email: "c@example.org".into(),
                size: 10,
                at: Some("2024-05-01T00:00:00+00:00".into()),
            },
        ]
    }

    #[test]
    fn numeric_sort_is_typed_not_lexicographic() {
        let mut data = rows();
        sort_rows(&Spec, "size", SortDirection::Asc, &mut data);
        let order: Vec<u64> = data.iter().map(|r| r.size).collect();
        assert_eq!(order, vec![2, 10, 10], "2 must sort before 10");
    }

    #[test]
    fn nulls_are_last_in_both_directions() {
        let mut asc = rows();
        sort_rows(&Spec, "at", SortDirection::Asc, &mut asc);
        let asc_order: Vec<&str> = asc.iter().map(|r| r.email.as_str()).collect();
        assert_eq!(
            asc_order,
            vec!["c@example.org", "a@example.org", "b@example.org"],
            "oldest first, absent last"
        );
        let mut desc = rows();
        sort_rows(&Spec, "at", SortDirection::Desc, &mut desc);
        let desc_order: Vec<&str> = desc.iter().map(|r| r.email.as_str()).collect();
        assert_eq!(
            desc_order,
            vec!["a@example.org", "c@example.org", "b@example.org"],
            "newest first, absent still last"
        );
    }

    #[test]
    fn equal_values_tie_break_on_the_stable_key() {
        let mut data = rows();
        sort_rows(&Spec, "size", SortDirection::Asc, &mut data);
        assert_eq!(data[1].email, "a@example.org");
        assert_eq!(data[2].email, "c@example.org");
    }

    #[test]
    fn filters_or_within_a_column_and_and_between_columns() {
        let filters = parse_filters(Some(r#"{"size":["2","10"]}"#), COLUMNS).unwrap();
        assert!(matches(&Spec, &filters, None, &rows()[1]));
    }

    #[test]
    fn unknown_columns_and_malformed_filters_are_rejected() {
        let unknown = parse_filters(Some(r#"{"nope":["x"]}"#), COLUMNS).unwrap_err();
        assert_eq!(unknown.code(), "table.query");
        let malformed = parse_filters(Some("{"), COLUMNS).unwrap_err();
        assert_eq!(malformed.code(), "table.query");
        assert_eq!(
            parse_sort(&Spec, Some("drop"), None).unwrap_err().code(),
            "table.query"
        );
    }

    #[test]
    fn empty_filter_value_selects_the_absent_value_only() {
        let filters = parse_filters(Some(r#"{"at":[""]}"#), COLUMNS).unwrap();
        assert!(matches(&Spec, &filters, None, &rows()[0]));
        assert!(!matches(&Spec, &filters, None, &rows()[1]));
    }

    #[test]
    fn facet_counts_options_and_excludes_its_own_column_filter() {
        let filters = parse_filters(Some(r#"{"size":["2"]}"#), COLUMNS).unwrap();
        let options = facet(&Spec, "size", None, &filters, &rows());
        let counts: BTreeMap<String, u64> =
            options.into_iter().map(|o| (o.value, o.count)).collect();
        assert_eq!(counts.get("2"), Some(&1));
        assert_eq!(counts.get("10"), Some(&2));
    }

    /// A spec that projects an absent cell as `Some("")`, exactly as the accounts, lists and
    /// queue specs do (`unwrap_or_default`, `join(", ")`, `map_or(String::new(), …)`).
    struct EmptyCellSpec;

    const EMPTY_COLUMNS: &[&str] = &["email", "description"];

    impl TableSpec for EmptyCellSpec {
        type Row = Row;

        fn columns(&self) -> &'static [&'static str] {
            EMPTY_COLUMNS
        }

        fn value(&self, row: &Self::Row, column: &'static str) -> Option<String> {
            match column {
                // `at: None` renders as the empty string, not as `Option::None`.
                "description" => Some(row.at.clone().unwrap_or_default()),
                "email" => Some(row.email.clone()),
                _ => None,
            }
        }

        fn search_text(&self, row: &Self::Row, column: &'static str) -> Option<String> {
            self.value(row, column)
        }

        fn sort_value(&self, row: &Self::Row, column: &'static str) -> SortValue {
            match column {
                "description" => row.at.clone().map_or(SortValue::Absent, SortValue::Text),
                _ => SortValue::Text(self.value(row, column).unwrap_or_default()),
            }
        }

        fn key(&self, row: &Self::Row) -> String {
            row.email.clone()
        }

        fn default_sort(&self) -> &'static str {
            "email"
        }

        fn default_direction(&self) -> SortDirection {
            SortDirection::Asc
        }
    }

    /// RED regression for the two reviewer-confirmed classes.
    ///
    /// Class 1: an empty `filters` array means "no filter on this column", so parsing it must
    /// leave no active filter (`Filters::by_column` empty) — that also stops the audit SQL from
    /// building `IN ()` for a cleared checkbox filter.
    /// Class 2: when a column projects an absent value as `Some("")`, the empty filter value and
    /// the `""` facet option must select exactly those rows, while `"0"`/`"false"` stay distinct.
    #[test]
    fn empty_arrays_are_unfiltered_and_empty_cell_filters_match_absent_rows() {
        // Class 1: an explicitly empty array is the canonical "cleared" state.
        let cleared = parse_filters(Some(r#"{"description":[]}"#), EMPTY_COLUMNS).unwrap();
        assert!(
            cleared.by_column().next().is_none(),
            "an empty array must not create an active filter"
        );

        // Class 2: the facet offers "" for rows whose description cell is empty …
        let options = facet(&EmptyCellSpec, "description", None, &cleared, &rows());
        let empty_count = options
            .iter()
            .find(|o| o.value.is_empty())
            .map_or(0, |o| o.count);
        assert_eq!(empty_count, 1, "one row displays an empty description");

        // … and filtering by that offered "" selects exactly those rows.
        let empty_only = parse_filters(Some(r#"{"description":[""]}"#), EMPTY_COLUMNS).unwrap();
        assert!(
            matches(&EmptyCellSpec, &empty_only, None, &rows()[0]),
            "the offered empty option must select the row with the empty cell"
        );
        assert!(
            !matches(&EmptyCellSpec, &empty_only, None, &rows()[1]),
            "a row with a non-empty cell must not match the empty option"
        );

        // A different empty-looking token is not the empty value.
        let zero = parse_filters(Some(r#"{"description":["0"]}"#), EMPTY_COLUMNS).unwrap();
        assert!(
            !matches(&EmptyCellSpec, &zero, None, &rows()[0]),
            "0 is not the absent value"
        );
    }

    /// The facet-driven handler must pass the **unfiltered** set: only then can `facet` exclude
    /// its own column's filter. If a handler pre-filtered by the own column, the excluded option
    /// would be missing — this is the native-probe failure (`own_filter.total` too small).
    #[test]
    fn facets_exclude_their_own_filter_only_over_the_full_set() {
        let rows = rows();
        let own = parse_filters(Some(r#"{"size":["2"]}"#), COLUMNS).unwrap();

        // Over the full set the facet still offers every size, including the filtered one.
        let options = facet(&Spec, "size", None, &own, &rows);
        let values: BTreeSet<String> = options.into_iter().map(|o| o.value).collect();
        assert!(values.contains("2"), "own filter is excluded");
        assert!(values.contains("10"));
        assert_eq!(
            facet_page(facet(&Spec, "size", None, &own, &rows), 0, 50).total,
            2
        );

        // A pre-filtered set cannot recover the excluded option: this is the bug this test guards.
        let pre_filtered: Vec<Row> = rows
            .iter()
            .filter(|row| column_hit(&Spec, "size", &["2".to_owned()], row))
            .cloned()
            .collect();
        let leaked = facet(&Spec, "size", None, &own, &pre_filtered);
        let leaked_values: BTreeSet<String> = leaked.into_iter().map(|o| o.value).collect();
        assert!(
            !leaked_values.contains("10"),
            "pre-filtering drops options the facet must still offer"
        );
    }
}
