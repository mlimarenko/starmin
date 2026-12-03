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
import { toast } from 'sonner'

import { ApiError } from '@/api/client'
import type { QueuedDetail, PageQueuedSummary } from '@/api/endpoints'
import { queryKeys } from '@/api/queries'
import { formatError, LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const api = vi.hoisted(() => ({
  retryQueued: vi.fn(),
  deleteQueued: vi.fn(),
}))

vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }))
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
      { address: 'a@example.org', status: 'scheduled', retry_count: 0 },
      { address: 'b@example.org', status: 'completed', retry_count: 1 },
    ],
  }
}

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  api.retryQueued.mockReset()
  api.deleteQueued.mockReset()
  vi.mocked(toast.success).mockReset()
  vi.mocked(toast.error).mockReset()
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
function buttonByText(root: ParentNode, label: string): HTMLButtonElement | undefined {
  return [...root.querySelectorAll('button')].find(
    (element) => element.textContent?.trim() === label,
  ) as HTMLButtonElement | undefined
}

async function mount() {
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
  // Let the current-user query resolve so queue actions are permitted.
  await act(async () => {})
  return { client, container, root }
}

describe('Queue single actions', () => {
  it('sends one delete request while the confirmation is pending', async () => {
    let finish!: () => void
    api.deleteQueued.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve
        }),
    )
    const { client, container, root } = await mount()
    try {
      await act(async () =>
        container.querySelector<HTMLButtonElement>('[aria-label="Delete"]')!.click(),
      )
      const dialog = document.querySelector('[role="alertdialog"]')!
      const action = buttonByText(dialog, 'Delete')!
      await act(async () => action.click())
      expect(api.deleteQueued).toHaveBeenCalledTimes(1)

      await act(async () => action.click())
      expect(api.deleteQueued).toHaveBeenCalledTimes(1)
      expect(action.disabled).toBe(true)

      await act(async () => finish())
      expect(document.querySelector('[role="alertdialog"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('shows a translated error when a row retry fails, without backend text', async () => {
    const failure = new ApiError(503, 'unknown.code', 'private upstream detail')
    api.retryQueued.mockRejectedValue(failure)
    const { client, container, root } = await mount()
    try {
      await act(async () =>
        container.querySelector<HTMLButtonElement>('[aria-label="Retry now"]')!.click(),
      )
      await act(async () => {})
      expect(toast.error).toHaveBeenCalledExactlyOnceWith(formatError(failure, 'en'))
      expect(vi.mocked(toast.error).mock.calls[0][0]).not.toContain('private upstream detail')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })
})
