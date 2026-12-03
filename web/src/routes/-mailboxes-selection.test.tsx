// @vitest-environment jsdom
import type { ReactNode } from 'react'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { createMemoryHistory, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'

import type { AccountSummary, ListDetail, PageListSummary, TableQuery } from '@/api/endpoints'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const selectionActionsSelector = '[role="group"][aria-label="Selection actions"]'

const { accounts, lists, list, updateList } = vi.hoisted(() => ({
  accounts: vi.fn(),
  lists: vi.fn(),
  list: vi.fn(),
  updateList: vi.fn(),
}))

vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
// A native select keeps the choice interaction testable without a pointer.
vi.mock('@/components/ui/select', () => {
  interface SelectMockProps {
    value?: string
    onValueChange?: (value: string) => void
    children?: ReactNode
  }
  const passthrough = ({ children }: SelectMockProps) => <>{children}</>
  return {
    Select: ({ value, onValueChange, children }: SelectMockProps) => (
      <select
        value={value}
        onChange={(event) => onValueChange?.(event.target.value)}
        aria-label="select"
      >
        {children}
      </select>
    ),
    SelectTrigger: passthrough,
    SelectValue: () => null,
    SelectContent: passthrough,
    SelectItem: ({ value, children }: SelectMockProps) => <option value={value}>{children}</option>,
  }
})

vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  authMe: () =>
    Promise.resolve({
      csrf_token: 'token',
      can_manage: true,
      can_read_mail: false,
      can_manage_mail: true,
      can_view_audit: false,
      can_view_metrics: true,
    }),
  accounts: (params: TableQuery) => accounts(params),
  accountFacets: () => Promise.resolve({ total: 1, items: [{ value: bob.email, count: 1 }] }),
  lists: () => lists(),
  list: (id: string) => list(id),
  updateList: (id: string, body: unknown) => updateList(id, body),
  domains: () => Promise.resolve([]),
}))

const alice: AccountSummary = {
  id: 'a',
  email: 'alice@example.com',
  domain: 'example.com',
  kind: 'User',
  locked: false,
  aliases: [],
  description: 'Пример очень длинного имени с эмодзи 🚀 и юникодом',
  used_bytes: 0,
  quota_bytes: null,
}

const teamList: PageListSummary['items'][number] = {
  id: 'l1',
  email: 'team@example.com',
  domain: 'example.com',
  description: null,
  member_count: 0,
  aliases: [],
}

const bob: AccountSummary = {
  id: 'b',
  email: 'bob@example.com',
  domain: 'example.com',
  kind: 'User',
  locked: false,
  aliases: [],
  description: null,
  used_bytes: 0,
  quota_bytes: null,
}

beforeEach(() => {
  accounts.mockReset()
  lists.mockReset()
  list.mockReset()
  updateList.mockReset()
  accounts.mockResolvedValue({ total: 1, items: [alice] })
  lists.mockResolvedValue({ total: 1, items: [teamList] })
  list.mockResolvedValue({
    ...teamList,
    members: [{ address: 'existing@example.com', kind: 'external' }],
  } satisfies ListDetail)
  updateList.mockImplementation((_id: string, body: unknown) =>
    Promise.resolve({ ...teamList, members: [], body }),
  )
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.spyOn(window, 'scrollTo').mockImplementation(() => {})
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
})

afterEach(() => {
  document.body.innerHTML = ''
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

/** A button whose visible text equals `label`. */
function buttonByText(root: ParentNode, label: string): HTMLButtonElement | undefined {
  return [...root.querySelectorAll('button')].find(
    (element) => element.textContent?.trim() === label,
  ) as HTMLButtonElement | undefined
}

interface Rendered {
  client: QueryClient
  root: ReturnType<typeof createRoot>
  container: HTMLDivElement
  router: ReturnType<typeof createRouter<typeof routeTree>>
}

/** Render the mailboxes page with a settled query cache. */
async function renderPage(): Promise<Rendered> {
  const client = new QueryClient({
    defaultOptions: { queries: { staleTime: Infinity, retry: false } },
  })

  const router = createRouter({
    routeTree,
    history: createMemoryHistory({ initialEntries: ['/mailboxes'] }),
    context: { queryClient: client },
  })
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () => {
    await router.load()
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider>
          <RouterProvider router={router} />
        </I18nProvider>
      </QueryClientProvider>,
    )
  })
  await vi.waitFor(() => {
    expect(container.querySelector(`[aria-label="Select ${alice.email}"]`)).not.toBeNull()
  })
  return { client, root, container, router }
}

async function selectRow(container: HTMLDivElement, email: string) {
  const box = await vi.waitFor(() => {
    const found = container.querySelector<HTMLInputElement>(`[aria-label="Select ${email}"]`)
    expect(found).not.toBeNull()
    expect(found?.disabled).toBe(false)
    return found!
  })
  await act(async () => box.click())
}

/** Open the add-to-list dialog, choose a list and confirm; return the dialog. */
async function confirmAddToList(container: HTMLDivElement, listId: string) {
  const actions = container.querySelector(selectionActionsSelector)
  const addButton = buttonByText(actions as HTMLElement, 'Add to a list')
  await act(async () => addButton?.click())
  const dialog = document.querySelector('[role="alertdialog"]')
  const choice = dialog?.querySelector('select')
  await act(async () => {
    if (choice) {
      choice.value = listId
      choice.dispatchEvent(new Event('change', { bubbles: true }))
    }
  })
  const confirm = buttonByText(dialog as HTMLElement, 'Confirm')
  await act(async () => confirm?.click())
  await act(async () => {})
  return dialog
}

describe('Mailbox selection actions', () => {
  it('keeps the focused facet available while replacing rows', async () => {
    const { client, root, container } = await renderPage()
    let resolveRead: (value: { total: number; items: AccountSummary[] }) => void = () => {}
    try {
      const trigger = container.querySelector<HTMLButtonElement>(
        'button[aria-label="Filter: Address"]',
      )!
      await act(async () => trigger.click())
      const option = await vi.waitFor(() => {
        const checkbox = document.querySelector<HTMLButtonElement>(
          '[role="dialog"] [role="checkbox"]',
        )
        expect(checkbox?.closest('label')?.textContent).toContain(bob.email)
        return checkbox!
      })
      accounts.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveRead = resolve
          }),
      )

      await act(async () => {
        option.focus()
        option.click()
      })
      await vi.waitFor(() => {
        expect(accounts).toHaveBeenLastCalledWith(
          expect.objectContaining({ filters: JSON.stringify({ email: [bob.email] }) }),
        )
        expect(document.activeElement).toBe(option)
        expect(option.getAttribute('aria-checked')).toBe('true')
        expect(container.querySelector(`[aria-label="Select ${alice.email}"]`)).toBeNull()
      })

      await act(async () => resolveRead({ total: 1, items: [bob] }))
      await vi.waitFor(() => {
        expect(container.querySelector(`[aria-label="Select ${bob.email}"]`)).not.toBeNull()
        expect(document.activeElement).toBe(option)
      })
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('restores the selected row after an explicitly pending sorted-page read', async () => {
    const { client, root, container, router } = await renderPage()
    let resolveRead: (value: { total: number; items: AccountSummary[] }) => void = () => {}
    try {
      await selectRow(container, alice.email)
      accounts.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveRead = resolve
          }),
      )
      await act(async () => {
        await router.navigate({
          to: '/mailboxes',
          search: { sort_by: 'email', sort_direction: 'desc' },
        })
      })
      await vi.waitFor(() => {
        expect(accounts).toHaveBeenLastCalledWith(
          expect.objectContaining({ sort_by: 'email', sort_direction: 'desc' }),
        )
        expect(container.querySelector(`[aria-label="Select ${alice.email}"]`)).toBeNull()
      })
      await act(async () => resolveRead({ total: 1, items: [alice] }))
      await vi.waitFor(() => {
        expect(container.querySelector(selectionActionsSelector)?.textContent).toContain(
          '1 selected',
        )
        expect(
          container
            .querySelector(`[aria-label="Select ${alice.email}"]`)
            ?.getAttribute('aria-checked'),
        ).toBe('true')
      })
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('retains selection through URL page-size/sort and history changes, but clears it for a new search', async () => {
    const { client, root, container, router } = await renderPage()
    try {
      await selectRow(container, alice.email)
      const size = container.querySelector<HTMLSelectElement>('nav select')!
      await act(async () => {
        size.value = '100'
        size.dispatchEvent(new Event('change', { bubbles: true }))
      })
      await vi.waitFor(() => {
        expect(router.state.location.search).toMatchObject({ per_page: 100 })
        expect(accounts).toHaveBeenLastCalledWith(
          expect.objectContaining({ per_page: 100, page: 0 }),
        )
        expect(container.querySelector(selectionActionsSelector)?.textContent).toContain(
          '1 selected',
        )
      })
      await act(async () => {
        await router.navigate({
          to: '/mailboxes',
          search: { per_page: 100, sort_by: 'email', sort_direction: 'desc' },
        })
      })
      await vi.waitFor(() => {
        expect(container.querySelector(selectionActionsSelector)?.textContent).toContain(
          '1 selected',
        )
      })
      await act(async () => router.history.back())
      await vi.waitFor(() => {
        expect(router.state.location.search).toMatchObject({ per_page: 100 })
        expect(router.state.location.search.sort_direction).toBeUndefined()
        expect(container.querySelector(selectionActionsSelector)?.textContent).toContain(
          '1 selected',
        )
      })
      await act(async () => router.history.back())
      await vi.waitFor(() => {
        expect(container.querySelector<HTMLSelectElement>('nav select')?.value).toBe('25')
        expect(container.querySelector(selectionActionsSelector)?.textContent).toContain(
          '1 selected',
        )
      })
      await act(async () => router.history.forward())
      await vi.waitFor(() => {
        expect(container.querySelector<HTMLSelectElement>('nav select')?.value).toBe('100')
        expect(container.querySelector(selectionActionsSelector)?.textContent).toContain(
          '1 selected',
        )
      })
      await act(async () => {
        await router.navigate({ to: '/mailboxes', search: { q: 'alice' } })
      })
      await vi.waitFor(() => {
        expect(router.state.location.search.q).toBe('alice')
        expect(container.querySelector(`[aria-label="Select ${alice.email}"]`)).not.toBeNull()
        expect(container.querySelector(selectionActionsSelector)).toBeNull()
      })
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('keeps explicit selections across pages and submits addresses from both pages', async () => {
    accounts.mockImplementation((params: TableQuery) =>
      Promise.resolve({ total: 26, items: params.page === 1 ? [bob] : [alice] }),
    )
    const { client, root, container, router } = await renderPage()
    try {
      await selectRow(container, alice.email)
      await act(async () => {
        await router.navigate({ to: '/mailboxes', search: { page: 1 } })
      })
      await act(async () => {
        await vi.waitFor(() => expect(container.textContent).toContain(bob.email))
      })
      expect(container.querySelector(selectionActionsSelector)?.textContent).toContain('1 selected')
      await selectRow(container, bob.email)
      expect(container.querySelector(selectionActionsSelector)?.textContent).toContain('2 selected')
      await confirmAddToList(container, 'l1')
      expect(updateList).toHaveBeenCalledWith('l1', {
        add_members: [alice.email, bob.email],
      })
      await act(async () => {
        await router.navigate({ to: '/mailboxes', search: {} })
      })
      await vi.waitFor(() => {
        expect(
          container
            .querySelector(`[aria-label="Select ${alice.email}"]`)
            ?.getAttribute('aria-checked'),
        ).toBe('true')
      })
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('shows the description column on every viewport without a sorting explainer', async () => {
    const { client, root, container } = await renderPage()
    try {
      const heading = [...container.querySelectorAll('th')].find((cell) =>
        cell.textContent?.includes('Description'),
      )!
      expect(heading).toBeDefined()
      expect(heading.className).not.toContain('hidden')
      const ownerCell = [...container.querySelectorAll('td')].find((cell) =>
        cell.textContent?.includes('Пример очень длинного имени'),
      )!
      expect(ownerCell.className).not.toContain('hidden')
      expect(ownerCell.className).toContain('whitespace-normal')
      expect(container.textContent).not.toContain('Used is sorted by quota percentage, not bytes.')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })
  it('stays reachable, preserves the selection and adds the selection to a list', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } })

    const router = createRouter({
      routeTree,
      history: createMemoryHistory({ initialEntries: ['/mailboxes'] }),
      context: { queryClient: client },
    })
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    try {
      await act(async () => {
        await router.load()
        root.render(
          <QueryClientProvider client={client}>
            <I18nProvider>
              <RouterProvider router={router} />
            </I18nProvider>
          </QueryClientProvider>,
        )
      })
      await vi.waitFor(() => {
        expect(container.querySelector(`[aria-label="Select ${alice.email}"]`)).not.toBeNull()
      })

      // The layout scrolls the rows inside, not the page.
      expect(
        container.querySelector('[role="region"][aria-label="Mailboxes table"]'),
      ).not.toBeNull()
      expect(container.textContent).toContain('alice@example.com')
      // The name column renders the free-form label, including long unicode text.
      expect(container.textContent).toContain('Пример очень длинного имени')

      const row = container.querySelector<HTMLInputElement>(
        '[aria-label="Select alice@example.com"]',
      )
      expect(row).not.toBeNull()
      await act(async () => row?.click())

      const actions = container.querySelector(selectionActionsSelector)
      expect(actions).not.toBeNull()
      expect(actions?.textContent).toContain('1 selected')

      const addButton = buttonByText(actions as HTMLElement, 'Add to a list')
      expect(addButton).toBeDefined()
      await act(async () => addButton?.click())

      const dialog = document.querySelector('[role="alertdialog"]')
      expect(dialog).not.toBeNull()
      expect(dialog?.textContent).toContain('alice@example.com')
      const choice = dialog?.querySelector('select')
      expect(choice).not.toBeNull()
      await act(async () => {
        if (choice) {
          choice.value = 'l1'
          choice.dispatchEvent(new Event('change', { bubbles: true }))
        }
      })
      const confirm = buttonByText(dialog as HTMLElement, 'Confirm')
      expect(confirm).toBeDefined()
      await act(async () => confirm?.click())
      await act(async () => {})

      expect(updateList).toHaveBeenCalledTimes(1)
      expect(updateList).toHaveBeenCalledWith('l1', {
        add_members: ['alice@example.com'],
      })
      // The selection is preserved while and after the action runs.
      expect(container.querySelector(selectionActionsSelector)?.textContent).toContain('1 selected')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('adds only the addresses that are not already members', async () => {
    accounts.mockResolvedValue({ total: 2, items: [alice, bob] })
    list.mockResolvedValue({
      ...teamList,
      members: [
        { address: 'alice@example.com', kind: 'mailbox' },
        { address: 'existing@example.com', kind: 'external' },
      ],
    } satisfies ListDetail)
    const { client, root, container } = await renderPage()
    try {
      await selectRow(container, 'alice@example.com')
      await selectRow(container, 'bob@example.com')
      await confirmAddToList(container, 'l1')

      // Only the new address is written, and the summary counts just it.
      expect(updateList).toHaveBeenCalledTimes(1)
      expect(updateList).toHaveBeenCalledWith('l1', {
        add_members: ['bob@example.com'],
      })
      expect(container.textContent).toContain('1 added')
      expect(container.textContent).not.toContain('2 added')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('does not patch the list and says so when every address is already a member', async () => {
    list.mockResolvedValue({
      ...teamList,
      members: [{ address: 'alice@example.com', kind: 'mailbox' }],
    } satisfies ListDetail)
    const { client, root, container } = await renderPage()
    try {
      await selectRow(container, 'alice@example.com')
      await confirmAddToList(container, 'l1')

      expect(updateList).not.toHaveBeenCalled()
      expect(container.textContent).toContain('1 already members')
      expect(container.textContent).not.toContain('1 added')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('reports a failed mailing-lists query instead of claiming none exist', async () => {
    lists.mockRejectedValue(new Error('lists unavailable'))
    const { client, root, container } = await renderPage()
    try {
      await selectRow(container, 'alice@example.com')
      const actions = container.querySelector(selectionActionsSelector)
      const addButton = buttonByText(actions as HTMLElement, 'Add to a list')
      await act(async () => addButton?.click())

      const dialog = document.querySelector('[role="alertdialog"]')
      expect(dialog).not.toBeNull()
      expect(dialog?.textContent).toContain('Could not load mailing lists.')
      expect(dialog?.textContent).not.toContain('No mailing lists exist yet.')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })
})
