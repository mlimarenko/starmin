// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import {
  defaultScheduler,
  notifyManager,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query'
import { createMemoryHistory, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'

import type { QueuedDetail, PageQueuedSummary } from '@/api/endpoints'
import { queryKeys } from '@/api/queries'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const api = vi.hoisted(() => ({ retryQueued: vi.fn(), deleteQueued: vi.fn() }))

vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('@/components/mailbox-overview', () => ({ MailboxOverview: () => null }))
vi.mock('@/components/mailbox-rules', () => ({ MailboxRules: () => null }))
vi.mock('@/components/mailbox-mail', () => ({ MailboxMail: () => null }))
vi.mock('@/components/password-dialog', () => ({ PasswordDialog: () => null }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  authMe: () =>
    Promise.resolve({
      csrf_token: 'token',
      can_manage: true,
      can_manage_queue: true,
      can_read_mail: false,
      can_manage_mail: false,
      can_view_audit: false,
      can_view_metrics: true,
    }),
  retryQueued: (...args: unknown[]) => api.retryQueued(...args),
  deleteQueued: (...args: unknown[]) => api.deleteQueued(...args),
}))

const list: PageQueuedSummary = {
  total: 1,
  items: [
    {
      id: 'q1',
      sender: 'sender@example.org',
      recipients: ['a@example.org', 'b@example.org'],
      created_at: '2024-05-01T10:00:00Z',
      next_retry: '2024-05-01T11:00:00Z',
      size: 1234,
      status: 'scheduled',
    },
  ],
}

function detail(): QueuedDetail {
  return {
    ...list.items[0],
    received_from_ip: '192.0.2.10',
    recipients_detail: [
      {
        address: 'a@example.org',
        status: 'scheduled',
        retry_count: 2,
        response_code: 451,
        message: '<img src=x onerror=alert(1)>',
      },
      { address: 'b@example.org', status: 'completed', retry_count: 1 },
    ],
  }
}

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  api.retryQueued.mockReset()
  api.deleteQueued.mockReset()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.spyOn(window, 'scrollTo').mockImplementation(() => {})
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
})

afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

/** A button whose visible text equals `label`. */
function buttonByText(container: HTMLElement, label: string): HTMLButtonElement | undefined {
  return [...container.querySelectorAll('button')].find(
    (element) => element.textContent?.trim() === label,
  ) as HTMLButtonElement | undefined
}

describe('Native queue details', () => {
  it('renders recipient metadata as text and offers only whole-message actions', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } })

    client.setQueryData(queryKeys.queue({ q: undefined, page: 0, per_page: 25 }), list)
    client.setQueryData(queryKeys.queued('q1'), detail())

    const router = createRouter({
      routeTree,
      history: createMemoryHistory({ initialEntries: ['/queue'] }),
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

      await act(async () => buttonByText(container, 'sender@example.org')?.click())
      const sheet = document.querySelector<HTMLElement>('[role="dialog"]')!
      expect(sheet.textContent).toContain('a@example.org')
      expect(sheet.textContent).toContain('Retries: 2')
      expect(sheet.textContent).toContain('Code: 451')
      expect(sheet.textContent).toContain('<img src=x onerror=alert(1)>')
      expect(sheet.querySelector('img')).toBeNull()
      expect(sheet.querySelectorAll('li button')).toHaveLength(0)
      expect(buttonByText(sheet, 'Retry now')?.disabled).toBe(false)
      expect(buttonByText(sheet, 'Delete')?.disabled).toBe(false)

      // Stock queue recipients stay read-only even when more than one is pending.
      await act(async () => {
        client.setQueryData(queryKeys.queued('q1'), {
          ...detail(),
          recipients: [...detail().recipients, 'c@example.org'],
          recipients_detail: [
            ...detail().recipients_detail,
            { address: 'c@example.org', status: 'temporary_failure', retry_count: 1 },
          ],
        })
      })
      expect(sheet.textContent).toContain('c@example.org')
      expect(sheet.querySelectorAll('li button')).toHaveLength(0)
      expect(api.retryQueued).not.toHaveBeenCalled()
      expect(api.deleteQueued).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })
})
