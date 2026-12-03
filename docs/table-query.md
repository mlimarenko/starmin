# Table query contract

Four list endpoints share one query surface — mailboxes, mailing lists, the delivery queue and
the audit log — plus a facet endpoint beside each. The rules live in `backend/src/table_query.rs`
(shared) and in the section modules; this document is the version contract the web client codes
against.

| List route | Facet route | Facet operation id |
| --- | --- | --- |
| `GET /api/v1/accounts` | `GET /api/v1/accounts/facets` | `account_facets` |
| `GET /api/v1/lists` | `GET /api/v1/lists/facets` | `list_facets` |
| `GET /api/v1/queue` | `GET /api/v1/queue/facets` | `queue_facets` |
| `GET /api/v1/audit` | `GET /api/v1/audit/facets` | `audit_facets` |

The operation ids are unique across the document, so the generated client exposes distinct
`accountFacets`, `listFacets`, `queueFacets` and `auditFacets` functions.

## List query parameters

| Parameter | Meaning |
| --- | --- |
| `q` | Case-folded needle searched across every column the table shows (the columns below). |
| `sort_by` | Column to order by; must be one of the section's columns. |
| `sort_direction` | `asc` or `desc`; defaults to `asc` when `sort_by` is supplied, otherwise to the section default. |
| `filters` | JSON object mapping a column to the string values kept for it. |
| `page` | Zero-based page index; default `0`. |
| `per_page` | Page size; unchanged per section (accounts/lists/queue clamp 1–500, audit 1–200). |

### `q`

`q` is trimmed and Unicode-lowercased before matching, and matched as a substring. It sees:
the email or address, the description, the member count, the domain and aliases for the
directory; the sender, recipients, canonical creation time, size and status for the queue; and
the time, actor, action, target and outcome for the audit log. Array-valued cells (aliases,
recipients) are searched as their joined text, so every individual address is visible to `q`.

### `filters`

`filters` is a JSON object of `column -> string[]`. Values **OR** within a column and columns
**AND** between each other. Every value is a string matched by **exact equality** against the
cell's canonical text — the same rule the local UI dataset uses — so a numeric or boolean column
is filtered by its exact decimal (`"1024"`) or `"true"`/`"false"` text.

An array-valued cell (aliases, recipients) is filtered **one element at a time**: a value selects
a row when it equals one of the addresses exactly, never a substring, and a facet emits each
address as its own option. An overlapping name (`ann@example.org`) is therefore not selected by
`a@example.org`, and a repeated address is not counted twice.

An **empty array** (`{"column":[]}`) is the canonical "no filter on this column" — a cleared
checkbox set. It is dropped during parsing and never becomes an active filter, so neither the
in-memory match nor the audit SQL `IN` sees it.

The **empty string** (`{"column":[""]}`) names the *absent* value. A cell is absent when its
projection is `None` or the empty string — the sections render an absent description, alias list
or timestamp as `""` — and an array cell with no elements contributes the single value `""`.
Filtering with `""` therefore selects exactly the rows whose cell is absent, and never a `false`
or a `0`: those are the distinct strings `"false"` and `"0"`.

### Sorting

`sort_by`/`sort_direction` order the **whole matched set**, before `page`/`per_page` slice it.
Values are compared by type, not as locale text:

- mailbox usage (`used_bytes`) by the exact `used_bytes / quota_bytes` ratio, not absolute
  bytes or rounded percentages; unlimited/zero quotas sort last in both directions;
- numbers (`member_count`, `size`) numerically, so `2` sorts before `10`;
- dates (`created_at`, `at`) as canonical UTC RFC 3339, which is chronological;
- everything else as case-folded text.

An absent value sorts **last in both directions** (`asc` and `desc`), never first. Equal values
keep a stable order by the row's identity (`id`), so paging never duplicates or skips a row.
Mailbox usage filters/facets still identify the displayed byte amount; changing its sort key
does not change those values. Quota fill can exceed 100% and is never clamped for ordering.

Array-valued cells sort on a deterministic single value: aliases and queue recipients on their
**minimum** address, lower-cased, so the order never depends on how Stalwart enumerated the map.

An absent scalar cell (`None` or the empty string) also sorts as absent, so `nulls last` covers
both.

### Section columns and defaults

| Section | Columns | Default |
| --- | --- | --- |
| accounts | `email`, `description`, `used_bytes`, `aliases`, `domain`, `locked` | `email` `asc` |
| lists | `email`, `description`, `member_count`, `aliases`, `domain` | `email` `asc` |
| queue | `sender`, `recipients`, `created_at`, `size`, `status` | `created_at` `desc` |
| audit | `at`, `actor`, `action`, `target`, `outcome` | `at` `desc` |

`actor` is the operator's display name with the login as fallback when the name is blank.
Utility columns (row selection, action buttons, the audit details expander) and the audit `id`
are not filterable, sortable or facetable.

## Facet query parameters

| Parameter | Meaning |
| --- | --- |
| `column` | Required; the column whose distinct values are counted. Must be in the section's columns. |
| `q` | The same global needle as the list route. |
| `filters` | The same filter object as the list route. |
| `search` | Case-folded needle applied to the **option values** themselves. |
| `page` | Zero-based option page; default `0`. |
| `per_page` | Options per page; default `50`, clamped to `1..=100`. |

The response is `TableFacetPage`: `total` counts every distinct option after `search`, and
`items` is a list of `{ value, count }` pairs.

A facet is computed **before pagination**, over the whole authorized matched set, so its counts
are not limited to the rows the current page shows. It obeys `q` and the filters on *other*
columns, but **ignores the filter on its own column** — the operator must still see every option
they could switch to. `count` is the number of rows carrying that value.

The audit facet counts and pages its groups in SQL (`count(DISTINCT …)` for `total`,
`GROUP BY … ORDER BY value ASC LIMIT/OFFSET` for the option page), so a log with many distinct
values never loads every group; the directory and queue facets compute the same result over the
bounded objects they already read. In every case `total` is the number of distinct options and
`items` holds at most `per_page` (≤ 100).

### Option values

Values are the canonical strings the table displays: plain strings as-is, booleans as `"true"`/
`"false"`, numbers as their decimal text, dates as RFC 3339 in UTC, and the absent value as `""`.

## Errors

A query rejected by the table handler answers `400` with the stable code `table.query` and an
English message. It is returned for an unknown column, `filters` that is not a JSON object of
string arrays, an unknown `sort_by`, and any over-long input. Malformed typed parameters,
including an invalid `sort_direction`, are rejected by the query parser with `400` before the
handler runs. Limits: `filters` at most 16 KiB encoded, at most 100 values per column, each value
at most 1024 bytes, and `q`/`search` at most 1024 bytes. Column names are matched against a fixed
allowlist and never reach SQL as text.

Authorization is unchanged: each route keeps the capability check it had before this contract
(`ViewDirectory` for the directory and queue, `ViewAudit` for the audit log).
