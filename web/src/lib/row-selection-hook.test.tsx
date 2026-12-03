// @vitest-environment jsdom
import { act, useEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useRowSelection } from './row-selection'

type Row = { id: string; name: string }
let current: ReturnType<typeof useRowSelection<Row>>
let root: Root
let container: HTMLDivElement
function Selection({ scope, rows }: { scope: string; rows: Row[] }) {
  const selection = useRowSelection(scope, rows, (row) => row.id)
  useEffect(() => {
    current = selection
  }, [selection])
  return null
}
const one = { id: 'one', name: 'First' }
const two = { id: 'two', name: 'Second' }

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.createElement('div')
  root = createRoot(container)
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})
async function render(rows: Row[], scope = 'dataset') {
  await act(async () => root.render(<Selection scope={scope} rows={rows} />))
}

describe('cross-page row selection', () => {
  it('retains explicit snapshots through loading, pagination and reordering for export and bulk actions', async () => {
    await render([one])
    await act(async () => current.toggle(one.id))
    await render([])
    expect(current.selectedRows).toEqual([one])
    expect(current.all).toBe(false)
    await render([two])
    await act(async () => current.toggle(two.id))
    await render([two, one])
    expect(current.selectedIds).toEqual(['one', 'two'])
    expect(current.selectedRows).toEqual([one, two])
    expect(current.all).toBe(true)
  })

  it('unselects the current page without clearing off-page selections', async () => {
    await render([one])
    await act(async () => current.selectAll(true))
    await render([two])
    await act(async () => current.selectAll(true))
    await act(async () => current.selectAll(false))
    expect(current.selectedIds).toEqual(['one'])
    await render([one])
    expect(current.all).toBe(true)
    await act(async () => current.clear())
    expect(current.selectedRows).toEqual([])
  })

  it('clears on dataset changes without resurrecting selection on history back', async () => {
    await render([one])
    await act(async () => current.toggle('one'))
    await render([one], 'filtered')
    expect(current.selectedIds).toEqual([])
    await render([one])
    expect(current.selectedIds).toEqual([])
  })

  it('retains all selected snapshots across large pages without selecting future rows', async () => {
    await render([one])
    await act(async () => current.toggle('one'))
    await render(
      Array.from({ length: 500 }, (_, index) => ({ id: String(index), name: String(index) })),
    )
    await act(async () => current.selectAll(true))
    expect(current.selectedIds).toHaveLength(501)
    expect(current.some).toBe(false)
    expect(current.all).toBe(true)
    await act(async () => current.toggle('400'))
    expect(current.selectedIds).not.toContain('400')
    await act(async () => current.toggle('400'))
    expect(current.selectedIds).toContain('400')
    await act(async () => current.selectAll(false))
    expect(current.selectedRows).toEqual([one])
  })
})
