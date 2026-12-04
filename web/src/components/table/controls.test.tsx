// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterContextProvider,
} from '@tanstack/react-router'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { accountFacets } from '@/api/endpoints'
import { I18nProvider } from '@/i18n/provider'
import { LocalDataTable, TableToolbar, TableColumnHead } from './controls'
import { useRemoteTable } from './remote-table'
import { Table, TableHeader, TableRow } from '@/components/ui/table'
import type { TableQuery } from '@/api/endpoints'
import { generateCsv, downloadCsv } from '@/lib/csv-export'
Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

const selectionActionsSelector = '[role="group"][aria-label="Actions"]'

vi.mock('@/api/endpoints', () => ({
  accountFacets: vi.fn(async () => ({ total: 0, items: [] })),
  listFacets: vi.fn(),
  queueFacets: vi.fn(),
  auditFacets: vi.fn(),
  nativeGroupFacets: vi.fn(),
  nativeResourceFacets: vi.fn(),
  nativeRoleFacets: vi.fn(),
  nativeOAuthClientFacets: vi.fn(),
}))
vi.mock('@/lib/csv-export', () => ({ generateCsv: vi.fn(() => 'csv'), downloadCsv: vi.fn() }))
const columns = [
  { id: 'name', header: 'Name' },
  { id: 'count', header: 'Count', dataType: 'number' as const },
]
const items = [
  { id: 'a', name: 'Beta', count: 10 },
  { id: 'b', name: 'Alpha', count: 2 },
]
afterEach(() => {
  vi.clearAllMocks()
  document.body.replaceChildren()
  localStorage.clear()
})

async function mount(element: React.ReactNode) {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const router = createRouter({ routeTree: createRootRoute(), history: createMemoryHistory() })
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <RouterContextProvider router={router}>
          <I18nProvider>{element}</I18nProvider>
        </RouterContextProvider>
      </QueryClientProvider>,
    ),
  )
  return {
    container,
    cleanup: async () => {
      await act(async () => root.unmount())
      client.clear()
    },
  }
}

describe('shared table controls', () => {
  it('selects only the visible page, retains selections after sorting, and exports off-page rows', async () => {
    const data = Array.from({ length: 110 }, (_, index) => ({
      id: String(index),
      name: `Row ${index}`,
      count: index,
    }))
    const view = await mount(
      <LocalDataTable data={data} columns={columns} rowKey={(row) => row.id} selectable />,
    )
    try {
      await act(async () =>
        view.container.querySelector<HTMLButtonElement>('thead [role="checkbox"]')!.click(),
      )
      expect(
        view.container.querySelectorAll('tbody [role="checkbox"][aria-checked="true"]'),
      ).toHaveLength(25)
      expect(
        view.container.querySelector('thead [role="checkbox"]')!.getAttribute('aria-checked'),
      ).toBe('true')
      await act(async () =>
        view.container.querySelector<HTMLButtonElement>('th[aria-sort] button')!.click(),
      )
      const exportButton = [
        ...view.container.querySelectorAll<HTMLButtonElement>(`${selectionActionsSelector} button`),
      ].at(-1)!
      await act(async () => exportButton.click())
      expect(generateCsv).toHaveBeenCalledWith(data.slice(0, 25), expect.any(Array))
      expect(view.container.querySelector(selectionActionsSelector)).not.toBeNull()
    } finally {
      await view.cleanup()
    }
  })

  it('exports only selected rows and their configured table columns', async () => {
    const view = await mount(
      <LocalDataTable
        data={items}
        columns={columns}
        rowKey={(row) => row.id}
        selectable
        exportFilename="report"
      />,
    )
    try {
      await act(async () =>
        view.container.querySelector<HTMLButtonElement>('tbody [role="checkbox"]')!.click(),
      )
      const exportButton = [
        ...view.container.querySelectorAll<HTMLButtonElement>(`${selectionActionsSelector} button`),
      ].at(-1)!
      await act(async () => exportButton.click())
      expect(generateCsv).toHaveBeenCalledWith(
        [items[0]],
        expect.arrayContaining([
          expect.objectContaining({ id: 'name' }),
          expect.objectContaining({ id: 'count' }),
        ]),
      )
      expect(downloadCsv).toHaveBeenCalledWith('csv', 'report')
    } finally {
      await view.cleanup()
    }
  })

  it('cycles sorting on the column header and sorts the whole local dataset numerically', async () => {
    const view = await mount(
      <LocalDataTable data={items} columns={columns} rowKey={(row) => row.id} />,
    )
    try {
      const header = view.container.querySelectorAll('th')[1]
      const sort = header.querySelector('button')!
      const counts = () =>
        [...view.container.querySelectorAll('tbody tr')].map(
          (row) => row.querySelectorAll('td')[1].textContent,
        )
      expect(counts()).toEqual(['10', '2'])
      await act(async () => sort.click())
      expect(header.getAttribute('aria-sort')).toBe('ascending')
      expect(counts()).toEqual(['2', '10'])
      await act(async () => sort.click())
      expect(header.getAttribute('aria-sort')).toBe('descending')
      expect(counts()).toEqual(['10', '2'])
      await act(async () => sort.click())
      expect(header.getAttribute('aria-sort')).toBe('none')
    } finally {
      await view.cleanup()
    }
  })

  it('resets pagination atomically for every remote table control', async () => {
    const change = vi.fn()
    function Harness() {
      const controls = useRemoteTable(
        'accounts',
        columns,
        { q: 'old', page: 7, filters: '{"name":["Beta"]}' },
        change,
      )
      return (
        <>
          <TableToolbar controls={controls} />
          <Table>
            <TableHeader>
              <TableRow>
                <TableColumnHead column={columns[1]} controls={controls} />
              </TableRow>
            </TableHeader>
          </Table>
        </>
      )
    }
    const view = await mount(<Harness />)
    try {
      await act(async () =>
        view.container
          .querySelector('th button')!
          .dispatchEvent(new MouseEvent('click', { bubbles: true })),
      )
      const next: TableQuery = change.mock.calls.at(-1)![0]
      expect(next).toMatchObject({
        q: 'old',
        sort_by: 'count',
        sort_direction: 'asc',
        filters: '{"name":["Beta"]}',
      })
      expect(next.page).toBeUndefined()
      const reset = [...view.container.querySelectorAll('button')].find(
        (button) => button.textContent === 'Reset table',
      )!
      await act(async () => reset.click())
      expect(change).toHaveBeenLastCalledWith({})
    } finally {
      await view.cleanup()
    }
  })

  it('keeps the toolbar and column controls in an empty table', async () => {
    const view = await mount(
      <LocalDataTable data={[]} columns={columns} rowKey={(row) => String(row)} />,
    )
    try {
      expect(view.container.querySelector('[data-slot="table-toolbar"]')).not.toBeNull()
      expect(view.container.querySelectorAll('th')).toHaveLength(2)
      expect(view.container.querySelector('tbody td')!.getAttribute('colspan')).toBe('2')
      expect(view.container.querySelector('input')).not.toBeNull()
    } finally {
      await view.cleanup()
    }
  })
  it('uses the section-specific message for a genuinely empty dataset', async () => {
    const view = await mount(
      <LocalDataTable
        data={[]}
        columns={columns}
        rowKey={(row) => String(row)}
        emptyMessage="No custom rules configured."
      />,
    )
    try {
      expect(view.container.querySelector('tbody')!.textContent).toBe('No custom rules configured.')
    } finally {
      await view.cleanup()
    }
  })
  it('queries remote facets only when opened and loads later option pages', async () => {
    const fetch = vi.mocked(accountFacets).mockImplementation(async (params) => ({
      total: 51,
      items:
        params.page === 0
          ? Array.from({ length: 50 }, (_, index) => ({ value: `option-${index}`, count: 1 }))
          : [{ value: 'last-option', count: 2 }],
    }))
    function Harness() {
      const controls = useRemoteTable(
        'accounts',
        columns,
        { q: 'all-columns', page: 8, filters: '{"count":["2"]}' },
        vi.fn(),
      )
      return (
        <Table>
          <TableHeader>
            <TableRow>
              <TableColumnHead column={columns[0]} controls={controls} />
            </TableRow>
          </TableHeader>
        </Table>
      )
    }
    const view = await mount(<Harness />)
    try {
      expect(fetch).not.toHaveBeenCalled()
      await act(async () =>
        (view.container.querySelectorAll('th button')[1] as HTMLButtonElement).click(),
      )
      await act(async () => {
        await vi.waitFor(() =>
          expect(document.querySelectorAll('[role="checkbox"]')).toHaveLength(50),
        )
      })
      expect(fetch).toHaveBeenCalledWith({
        column: 'name',
        q: 'all-columns',
        filters: '{"count":["2"]}',
        search: undefined,
        page: 0,
        per_page: 50,
      })
      const more = [...document.querySelectorAll('button')].find((button) =>
        /Load more|Показать ещё/.test(button.textContent!),
      )!
      await act(async () => more.click())
      await act(async () => {
        await vi.waitFor(() =>
          expect(document.querySelectorAll('[role="checkbox"]')).toHaveLength(51),
        )
      })
      expect(fetch.mock.calls.at(-1)![0].page).toBe(1)
      expect(document.body.textContent).toContain('last-option')
    } finally {
      await view.cleanup()
    }
  })
  it('shows facet errors with retry rather than manufacturing an empty option list', async () => {
    vi.mocked(accountFacets).mockRejectedValue(new Error('upstream unavailable'))
    function Harness() {
      const controls = useRemoteTable('accounts', columns, {}, vi.fn())
      return (
        <Table>
          <TableHeader>
            <TableRow>
              <TableColumnHead column={columns[0]} controls={controls} />
            </TableRow>
          </TableHeader>
        </Table>
      )
    }
    const view = await mount(<Harness />)
    try {
      await act(async () =>
        (view.container.querySelectorAll('th button')[1] as HTMLButtonElement).click(),
      )
      await act(async () => {
        await vi.waitFor(() => expect(document.querySelector('[role="alert"]')).not.toBeNull())
      })
      expect(document.querySelector('[role="alert"] button')).not.toBeNull()
      expect(document.body.textContent).not.toMatch(/No matches found|Ничего не найдено/)
    } finally {
      await view.cleanup()
    }
  })
})
