/**
 * Explicit row selection within one filtered dataset. Pagination and ordering
 * do not change that dataset. Keep only explicitly selected row snapshots so
 * off-page actions and exports use the same complete selection.
 */

import { useState } from 'react'

/** Toggle one row without changing any other selected row. */
export function toggleSelection(selected: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(selected)
  if (next.has(id)) {
    next.delete(id)
  } else {
    next.add(id)
  }
  return next
}

/** Add every row of the page while retaining selected rows from other pages. */
export function selectAllOnPage(
  selected: ReadonlySet<string>,
  pageIds: readonly string[],
): Set<string> {
  const next = new Set(selected)
  for (const id of pageIds) {
    next.add(id)
  }
  return next
}

/** Whether every row of the page is selected; an empty page is never "all". */
export function isAllSelected(selected: ReadonlySet<string>, pageIds: readonly string[]): boolean {
  return pageIds.length > 0 && pageIds.every((id) => selected.has(id))
}

/** Whether some, but not all, rows of the page are selected (indeterminate). */
export function isSomeSelected(selected: ReadonlySet<string>, pageIds: readonly string[]): boolean {
  return !isAllSelected(selected, pageIds) && pageIds.some((id) => selected.has(id))
}

export interface RowSelection {
  ids: ReadonlySet<string>
  selectedIds: string[]
  all: boolean
  some: boolean
  toggle: (id: string) => void
  selectAll: (checked: boolean) => void
  clear: () => void
}

/** Changing the filter/owner scope clears selection; page loading never does. */
export function useRowSelection<T>(
  scope: string,
  rows: readonly T[],
  rowKey: (row: T) => string,
): RowSelection & { selectedRows: T[] } {
  const [state, setState] = useState(() => ({ scope, rows: new Map<string, T>() }))
  const selected = state.scope === scope ? state.rows : new Map<string, T>()
  if (state.scope !== scope) setState({ scope, rows: selected })
  const visible = new Map(rows.map((row) => [rowKey(row), row]))
  const snapshots = new Map([...selected].map(([id, row]) => [id, visible.get(id) ?? row]))
  const ids = new Set(snapshots.keys())
  const pageIds = [...visible.keys()]
  const update = (next: ReadonlySet<string>) => {
    const retained = new Map<string, T>()
    for (const id of next) {
      const row = visible.get(id) ?? snapshots.get(id)
      if (row !== undefined) retained.set(id, row)
    }
    setState({ scope, rows: retained })
  }
  return {
    ids,
    selectedIds: [...ids],
    selectedRows: [...snapshots.values()],
    all: isAllSelected(ids, pageIds),
    some: isSomeSelected(ids, pageIds),
    toggle: (id: string) => update(toggleSelection(ids, id)),
    selectAll: (checked: boolean) =>
      update(
        checked
          ? selectAllOnPage(ids, pageIds)
          : new Set([...ids].filter((id) => !visible.has(id))),
      ),
    clear: () => update(new Set()),
  }
}
