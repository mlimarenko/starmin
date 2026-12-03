/** Coercers for URL search parameters (they arrive as `unknown`). */
import type { TableQuery } from '@/api/endpoints'
import { PAGE_SIZES, pageSize } from './pagination'

export function strParam(value: unknown): string | undefined {
  return typeof value === 'string' && value.length > 0 ? value : undefined
}

function numParam(value: unknown): number | undefined {
  const parsed = typeof value === 'number' ? value : Number(value)
  return Number.isInteger(parsed) && parsed > 0 ? parsed : undefined
}

export function filtersParam(value: unknown): Record<string, string[]> | undefined {
  if (typeof value !== 'string' || !value) return undefined
  try {
    const parsed = JSON.parse(value)
    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
      const result: Record<string, string[]> = {}
      for (const [k, v] of Object.entries(parsed)) {
        if (Array.isArray(v) && v.every((x) => typeof x === 'string')) {
          result[k] = v
        }
      }
      return Object.keys(result).length > 0 ? result : undefined
    }
  } catch {
    // ignore
  }
  return undefined
}

/** The same URL state drives every server-backed table and its facet requests. */
export function tableSearch(
  search: Record<string, unknown>,
  pageSizes: readonly number[] = PAGE_SIZES,
): TableQuery {
  return {
    q: strParam(search.q),
    page: numParam(search.page),
    per_page: search.per_page === undefined ? undefined : pageSize(search.per_page, pageSizes),
    sort_by: strParam(search.sort_by),
    sort_direction:
      search.sort_direction === 'asc' || search.sort_direction === 'desc'
        ? search.sort_direction
        : undefined,
    filters: strParam(search.filters),
  }
}

/** Pagination, page size and ordering do not change the selection's dataset. */
export function tableSelectionScope(search: Pick<TableQuery, 'q' | 'filters'>): string {
  const filters = Object.entries(filtersParam(search.filters) ?? {})
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([key, values]) => [key, [...values].sort()])
  return JSON.stringify([search.q ?? '', filters])
}
