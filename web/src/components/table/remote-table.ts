import type { UseQueryResult } from '@tanstack/react-query'
import type { TableQuery } from '@/api/endpoints'
import { filtersParam } from '@/lib/search-params'
import type { ColumnDef, TableControls } from './types'

export function currentTablePage<Data>(
  query: Pick<UseQueryResult<Data>, 'data' | 'isError' | 'isPlaceholderData'>,
) {
  return query.isError || query.isPlaceholderData ? undefined : query.data
}

/** URL-backed controls reset pagination in the same navigation as their query change. */
export function useRemoteTable<T>(
  resource: NonNullable<TableControls<T>['resource']>,
  columns: ColumnDef<T>[],
  search: TableQuery,
  onChange: (next: TableQuery) => void,
): TableControls<T> {
  return {
    columns,
    resource,
    q: search.q ?? '',
    filters: filtersParam(search.filters) ?? {},
    sort: search.sort_by
      ? { column: search.sort_by, direction: search.sort_direction ?? 'asc' }
      : undefined,
    onQ: (q) => onChange({ ...search, q: q || undefined, page: undefined }),
    onFilters: (filters) =>
      onChange({
        ...search,
        filters: Object.keys(filters).length ? JSON.stringify(filters) : undefined,
        page: undefined,
      }),
    onSort: (sort) =>
      onChange({
        ...search,
        sort_by: sort?.column,
        sort_direction: sort?.direction,
        page: undefined,
      }),
    onReset: () => onChange({}),
  }
}
