import type { ColumnDef, TableFacetOption, TableState } from './types'

function extractColumnValues<T>(item: T, column: ColumnDef<T>): string[] {
  const value = column.accessor
    ? column.accessor(item)
    : (item as Record<string, unknown>)[column.id]
  if (value == null || value === '') return ['']
  if (Array.isArray(value)) return value.length ? [...new Set(value.map(String))] : ['']
  return [String(value)]
}

function matches<T>(item: T, columns: ColumnDef<T>[], state: TableState, except?: string) {
  const q = state.q.trim().toLowerCase()
  if (
    q &&
    !columns.some((c) =>
      extractColumnValues(item, c).some(
        (v) => v.toLowerCase().includes(q) || c.filterLabel?.(v).toLowerCase().includes(q),
      ),
    )
  )
    return false
  return Object.entries(state.filters).every(([id, values]) => {
    if (id === except || !values.length) return true
    const column = columns.find((c) => c.id === id)
    return column !== undefined && extractColumnValues(item, column).some((v) => values.includes(v))
  })
}

export function compareValues(
  a: unknown,
  b: unknown,
  direction: 'asc' | 'desc',
  type = 'string',
): number {
  if (Array.isArray(a))
    a = a.length ? a.map((value) => String(value).toLowerCase()).sort()[0] : null
  if (Array.isArray(b))
    b = b.length ? b.map((value) => String(value).toLowerCase()).sort()[0] : null
  const emptyA = a == null || a === ''
  const emptyB = b == null || b === ''
  if (emptyA || emptyB) return emptyA === emptyB ? 0 : emptyA ? 1 : -1
  const result =
    type === 'number' || (typeof a === 'number' && typeof b === 'number')
      ? Number(a) - Number(b)
      : type === 'date'
        ? Date.parse(String(a)) - Date.parse(String(b))
        : type === 'boolean'
          ? Number(a === true || a === 'true') - Number(b === true || b === 'true')
          : String(a).toLowerCase() === String(b).toLowerCase()
            ? 0
            : String(a).toLowerCase() < String(b).toLowerCase()
              ? -1
              : 1
  return direction === 'asc' ? result : -result
}

export function filterAndSortLocalDataset<T>(
  items: readonly T[],
  columns: ColumnDef<T>[],
  state: TableState,
): T[] {
  const filtered = items.filter((item) => matches(item, columns, state))
  const column = columns.find((c) => c.id === state.sort?.column)
  if (!column || !state.sort) return filtered
  const direction = state.sort.direction
  return filtered
    .map((item, index) => ({ item, index }))
    .sort((a, b) => {
      const value = (item: T) =>
        column.accessor ? column.accessor(item) : (item as Record<string, unknown>)[column.id]
      return (
        compareValues(value(a.item), value(b.item), direction, column.dataType) || a.index - b.index
      )
    })
    .map((row) => row.item)
}

export function computeLocalColumnFacets<T>(
  items: readonly T[],
  column: ColumnDef<T>,
  columns: ColumnDef<T>[],
  state: TableState,
): TableFacetOption[] {
  const counts = new Map<string, number>()
  for (const item of items.filter((item) => matches(item, columns, state, column.id))) {
    for (const value of extractColumnValues(item, column))
      counts.set(value, (counts.get(value) ?? 0) + 1)
  }
  return [...counts]
    .map(([value, count]) => ({ value, count }))
    .sort((a, b) => compareValues(a.value, b.value, 'asc', column.dataType))
}
