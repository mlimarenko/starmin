// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  defaultScheduler,
  notifyManager,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query'
import { createMemoryHistory, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { queryKeys } from '@/api/queries'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const selectionActionsSelector = '[role="group"][aria-label="Actions"]'

const api = vi.hoisted(() => ({
  authMe: vi.fn(),
  lists: vi.fn(),
  queue: vi.fn(),
  deleteList: vi.fn(),
  retryQueued: vi.fn(),
  deleteQueued: vi.fn(),
}))
vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('@/api/endpoints', async (original) => ({
  ...(await original<typeof import('@/api/endpoints')>()),
  authMe: () => api.authMe(),
  lists: (params: unknown) => api.lists(params),
  queue: (params: unknown) => api.queue(params),
  deleteList: (id: string, confirm: string) => api.deleteList(id, confirm),
  retryQueued: (id: string) => api.retryQueued(id),
  deleteQueued: (id: string) => api.deleteQueued(id),
}))

const lists = ['one', 'two'].map((name, index) => ({
  id: `l${index}`,
  email: `${name}@example.com`,
  domain: 'example.com',
  description: null,
  aliases: [],
  member_count: 0,
}))
const queue = ['one', 'two'].map((name, index) => ({
  id: `q${index}`,
  sender: `${name}@example.com`,
  recipients: ['sink@example.org'],
  created_at: '2026-01-01T00:00:00Z',
  size: 1024,
  status: 'scheduled',
  next_retry: null,
  recipients_detail: [],
  received_from_ip: null,
}))

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  api.lists.mockReset().mockResolvedValue({ items: lists, total: 2 })
  api.queue.mockReset().mockResolvedValue({ items: queue, total: 2 })
  api.deleteList.mockReset().mockResolvedValue(undefined)
  api.retryQueued.mockReset().mockResolvedValue(undefined)
  api.deleteQueued.mockReset().mockResolvedValue(undefined)
})
afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.unstubAllGlobals()
})

async function mount(path: '/lists' | '/queue', canManage = true) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity }, mutations: { retry: false } },
  })
  const me = {
    csrf_token: 'token',
    can_manage: canManage,
    can_manage_queue: canManage,
    can_view_audit: true,
    can_view_metrics: true,
    can_read_mail: false,
    can_manage_mail: false,
  }
  api.authMe.mockResolvedValue(me)
  client.setQueryData(queryKeys.me, me)
  const router = createRouter({
    routeTree,
    history: createMemoryHistory({ initialEntries: [path] }),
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
  await act(async () => {
    await vi.waitFor(() => expect(container.querySelectorAll('tbody tr')).toHaveLength(2))
  })
  return {
    container,
    router,
    cleanup: async () => {
      await act(async () => root.unmount())
      client.clear()
    },
  }
}

async function selectAll(container: HTMLElement) {
  const checkbox = container.querySelector<HTMLButtonElement>(
    '[role="checkbox"][aria-label="Select all visible rows"]',
  )
  expect(checkbox).not.toBeNull()
  await act(async () => checkbox!.click())
}
async function button(scope: ParentNode, text: string) {
  const button = [...scope.querySelectorAll<HTMLButtonElement>('button')].find(
    (e) => e.textContent?.trim() === text,
  )
  expect(button).toBeDefined()
  await act(async () => button!.click())
}
async function confirm() {
  const dialog = document.querySelector('[role="alertdialog"]')
  expect(dialog).not.toBeNull()
  const input = dialog!.querySelector<HTMLInputElement>('input')
  if (input) {
    const label = input.labels?.[0]
    const count = label?.textContent?.match(/Type (\d+) to confirm/)?.[1]
    expect(count).toBeDefined()
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, count)
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
  }
  await button(dialog!, 'Confirm')
}

describe('canonical table bulk actions', () => {
  it.each(['/lists', '/queue'] as const)(
    'submits explicit selections from different pages in %s',
    async (path) => {
      const mock = path === '/lists' ? api.lists : api.queue
      const first = path === '/lists' ? lists : queue
      const next = first.map((item) => ({ ...item, id: `next-${item.id}` }))
      mock.mockImplementation((params: { page?: number }) =>
        Promise.resolve({ items: params.page ? next : first, total: 27 }),
      )
      const view = await mount(path)
      try {
        await selectAll(view.container)
        await act(async () => {
          await view.router.navigate({ to: path, search: { page: 1 } })
        })
        await act(async () => {
          await vi.waitFor(() =>
            expect(view.container.querySelector(selectionActionsSelector)?.textContent).toContain(
              '2 selected',
            ),
          )
        })
        await selectAll(view.container)
        expect(view.container.querySelector(selectionActionsSelector)?.textContent).toContain(
          '4 selected',
        )
        await button(
          view.container.querySelector(selectionActionsSelector)!,
          path === '/lists' ? 'Delete' : 'Retry now',
        )
        await confirm()
        await act(async () => {
          await vi.waitFor(() => expect(view.container.textContent).toContain('4 completed'))
        })
        const requests = path === '/lists' ? api.deleteList : api.retryQueued
        expect(requests.mock.calls.map((args) => args[0])).toEqual(
          [...first, ...next].map((item) => item.id),
        )
      } finally {
        await view.cleanup()
      }
    },
  )

  it('uses each selected list address as the stale-protected confirmation and reports partial failure', async () => {
    api.deleteList.mockImplementation((id: string) =>
      id === 'l1' ? Promise.reject({ code: 'address.taken' }) : Promise.resolve(),
    )
    const view = await mount('/lists')
    try {
      await selectAll(view.container)
      await button(view.container.querySelector(selectionActionsSelector)!, 'Delete')
      expect(api.deleteList).not.toHaveBeenCalled()
      expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain(
        'one@example.com',
      )
      expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain(
        'two@example.com',
      )
      await confirm()
      await act(async () => {
        await vi.waitFor(() =>
          expect(view.container.textContent).toContain('1 completed, 1 failed'),
        )
      })
      expect(api.deleteList.mock.calls).toEqual([
        ['l0', 'one@example.com'],
        ['l1', 'two@example.com'],
      ])
      expect(view.container.textContent).toContain('two@example.com')
    } finally {
      await view.cleanup()
    }
  })

  it.each(['Retry now', 'Delete'])(
    'runs %s for the selected queue ids only after confirmation',
    async (label) => {
      const view = await mount('/queue')
      try {
        await selectAll(view.container)
        await button(view.container.querySelector(selectionActionsSelector)!, label)
        expect(api.retryQueued).not.toHaveBeenCalled()
        expect(api.deleteQueued).not.toHaveBeenCalled()
        await confirm()
        await act(async () => {
          await vi.waitFor(() => expect(view.container.textContent).toContain('2 completed'))
        })
        expect((label === 'Delete' ? api.deleteQueued : api.retryQueued).mock.calls).toEqual([
          ['q0'],
          ['q1'],
        ])
        expect(label === 'Delete' ? api.retryQueued : api.deleteQueued).not.toHaveBeenCalled()
      } finally {
        await view.cleanup()
      }
    },
  )

  it('clears selection and open confirmation on URL/filter navigation and does not resurrect them on history back', async () => {
    const view = await mount('/lists')
    try {
      await selectAll(view.container)
      await button(view.container.querySelector(selectionActionsSelector)!, 'Delete')
      await act(async () => {
        await view.router.navigate({ to: '/lists', search: { q: 'other' } })
      })
      expect(view.container.querySelector(selectionActionsSelector)).toBeNull()
      expect(document.querySelector('[role="alertdialog"]')).toBeNull()
      await act(async () => view.router.history.back())
      expect(view.container.querySelector(selectionActionsSelector)).toBeNull()
      expect(api.deleteList).not.toHaveBeenCalled()
    } finally {
      await view.cleanup()
    }
  })

  it.each(['/lists', '/queue'] as const)(
    'offers only export to a read-only role in %s',
    async (path) => {
      const view = await mount(path, false)
      try {
        await selectAll(view.container)
        const actions = view.container.querySelector(selectionActionsSelector)!
        expect(actions.textContent).toContain('Export CSV')
        expect(actions.textContent).not.toContain('Delete')
        expect(actions.textContent).not.toContain('Retry now')
        expect(api.deleteList).not.toHaveBeenCalled()
        expect(api.deleteQueued).not.toHaveBeenCalled()
      } finally {
        await view.cleanup()
      }
    },
  )
})
