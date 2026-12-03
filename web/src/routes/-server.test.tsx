// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  QueryClient,
  QueryClientProvider,
  notifyManager,
  defaultScheduler,
} from '@tanstack/react-query'
import { createMemoryHistory, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { Me, Overview, SettingsView } from '@/api/endpoints'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const api = vi.hoisted(() => ({
  authMe: vi.fn(),
  serverSettings: vi.fn(),
  serverLogs: vi.fn(),
  accounts: vi.fn(),
  blockedIps: vi.fn(),
  domains: vi.fn(),
  metricsOverview: vi.fn(),
  metricsSeries: vi.fn(),
  metricsReport: vi.fn(),
}))
vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  ...api,
}))
const me: Me = {
  user_id: 1,
  role: 'admin',
  login: 'admin',
  name: 'Administrator',
  csrf_token: 'csrf',
  can_manage: true,
  can_manage_branding: true,
  can_manage_users: true,
  can_manage_mail: true,
  can_view_server: true,
  can_manage_server: true,
  can_run_server_actions: true,
  can_run_diagnostics: true,
  can_read_mail: true,
  can_view_audit: true,
  can_view_metrics: true,
  can_view_queue: true,
  can_manage_queue: true,
  can_view_rules: true,
  can_manage_rules: true,
  can_view_spam: true,
  can_manage_spam: true,
}
const data: SettingsView = {
  activation: 'unknown',
  listeners: [],
  settings: [
    { section: 'jmap', changes: { maxMethodCalls: 16, maxRequestSize: 8192 } },
    { section: 'system', changes: { maxConnections: 8192 } },
  ],
}

const overview: Overview = {
  polled_at: '2026-01-01T00:00:00Z',
  source_state: { state: 'ok' },
  queue_total: 0,
  server: {
    users: 5,
    domains: 1,
    memory_bytes: 1024,
    smtp_connections: 0,
    imap_connections: 1,
    delivery_connections: 0,
    http_connections: 1,
    pop3_connections: 0,
    sieve_connections: 0,
  },
  activity: {
    imap_appended: { value: 3, sources: ['stalwart_message_ingest_imap_append_total'] },
    auth_success: { value: 2, sources: ['stalwart_auth_success_total'] },
    auth_failed: { value: 1, sources: ['stalwart_auth_failed_total'] },
    jmap_calls: { value: 4, sources: ['stalwart_jmap_method_call_total'] },
  },
  delivered: { value: 1, sources: ['stalwart_delivery_delivered_total'] },
  failed: { value: 0, sources: ['stalwart_delivery_rcpt_to_failed_total'] },
  spam: { value: 0, sources: ['stalwart_message_ingest_spam_total'] },
  blocked: { value: 2, sources: ['stalwart_security_ip_blocked_total'] },
}

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('scrollTo', vi.fn())
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  api.authMe.mockReset().mockResolvedValue(me)
  api.serverSettings.mockReset().mockResolvedValue(data)
  api.serverLogs.mockReset().mockResolvedValue({
    available: true,
    entries: [],
    next_cursor: null,
    pagination_limited: false,
  })
  api.accounts.mockReset().mockResolvedValue({ items: [], total: 0, page: 0, per_page: 25 })
  api.blockedIps.mockReset().mockResolvedValue({ items: [] })
  api.domains.mockReset().mockResolvedValue([{ id: 'b', name: 'example.com' }])
  api.metricsOverview.mockReset().mockResolvedValue(overview)
  api.metricsSeries.mockReset().mockResolvedValue({
    window: '24h',
    from: '2025-12-31T00:00:00Z',
    to: '2026-01-01T00:00:00Z',
    points: [],
    coverage: {
      complete: false,
      reason: 'unavailable',
      requested_seconds: 86400,
      covered_seconds: 0,
      sample_count: 0,
      expected_samples: 1440,
    },
  })
  api.metricsReport.mockReset().mockImplementation((kind: string) =>
    Promise.resolve({
      kind,
      source_state: { state: 'ok' },
      polled_at: overview.polled_at,
      queue_total: null,
      categories: [
        { name: 'ip_blocked', value: 2, sources: ['stalwart_security_ip_blocked_total'] },
      ],
    }),
  )
})
afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.unstubAllGlobals()
})

async function mount(entry = '/server') {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  })
  const router = createRouter({
    routeTree,
    history: createMemoryHistory({ initialEntries: [entry] }),
    context: { queryClient: client },
  })
  const root = createRoot(document.body.appendChild(document.createElement('div')))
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
  return {
    router,
    cleanup: async () => {
      await act(async () => root.unmount())
      client.clear()
    },
  }
}
function button(label: string) {
  const found = [...document.querySelectorAll<HTMLButtonElement>('button')].find(
    (item) => item.textContent?.trim() === label,
  )
  if (!found) throw new Error('Missing button: ' + label)
  return found
}

async function openMetric(key: string) {
  const value = document.querySelector(`[data-testid="metric-${key}"]`)!
  const action =
    value.parentElement?.querySelector('button') ??
    value.closest('[data-slot="card"]')?.querySelector('button')
  if (!action) throw new Error('Missing metric action: ' + key)
  await act(async () => action.click())
}

describe('dashboard details', () => {
  it('links native accounts and domains to the existing mailbox workspace', async () => {
    const view = await mount('/')
    try {
      await openMetric('users')
      expect(document.querySelector('[role="dialog"] a[href="/mailboxes"]')).not.toBeNull()
      await act(async () => button('Close').click())
      await openMetric('domains')
      const link = [...document.querySelectorAll<HTMLAnchorElement>('[role="dialog"] a')].find(
        (item) => item.textContent === 'example.com',
      )!
      expect(link.pathname).toBe('/mailboxes')
      expect(decodeURIComponent(link.search)).toContain('example.com')
      expect(api.domains).toHaveBeenCalledTimes(1)
    } finally {
      await view.cleanup()
    }
  })

  it('shows related events in the metric detail without the full log workspace', async () => {
    api.metricsReport.mockResolvedValue({
      kind: 'spam',
      source_state: { state: 'ok' },
      polled_at: overview.polled_at,
      queue_total: null,
      categories: [
        { name: 'ingested_ham', value: 7, sources: ['stalwart_message_ingest_ham_total'] },
      ],
    })
    api.serverLogs.mockResolvedValue({
      available: true,
      entries: [
        {
          id: 'log-1',
          timestamp: '2025-12-31T10:00:00Z',
          level: 'info',
          code: 'message-ingest.ham',
          category: 'message-ingest',
          details: [{ key: 'accountName', value: 'user@example.com' }],
          details_omitted: false,
        },
      ],
      next_cursor: null,
      pagination_limited: false,
    })
    const view = await mount('/?tab=spam')
    try {
      await act(async () => button('Ingested ham').click())
      const dialog = document.querySelector('[role="dialog"]')!
      expect(api.serverLogs).toHaveBeenCalledWith({
        limit: 20,
        cursor: undefined,
        event: 'message-ingest-ham',
      })
      expect(dialog.textContent).toContain('Value')
      expect(dialog.textContent).toContain('7')
      expect(dialog.textContent).toContain('Related events')
      expect(dialog.textContent).toContain('Message accepted')
      expect(dialog.textContent).toContain('Account: user@example.com')
      expect(dialog.querySelector('[data-slot="table-toolbar"]')).toBeNull()
      expect(dialog.textContent).not.toContain('Search loaded entries')
      expect(dialog.textContent).not.toContain('Entries to load')
      expect(dialog.textContent).not.toContain('Older entries')
      expect(dialog.querySelector('a[href="/server?tab=logs"]')).not.toBeNull()
    } finally {
      await view.cleanup()
    }
  })

  it('shows DKIM and DKIM2 failures newest first without dropping ties at the cutoff', async () => {
    api.metricsReport.mockResolvedValue({
      kind: 'spam',
      source_state: { state: 'ok' },
      polled_at: overview.polled_at,
      queue_total: null,
      categories: [
        {
          name: 'authentication_failures_dkim',
          value: 22,
          sources: ['stalwart_smtp_dkim_fail_total', 'stalwart_smtp_dkim2_fail_total'],
        },
      ],
    })
    api.serverLogs.mockImplementation(async ({ event }) => {
      if (event !== 'smtp-dkim-fail' && event !== 'smtp-dkim2-fail') {
        throw new Error('Expected an exact DKIM failure selector')
      }
      const dkim2 = event === 'smtp-dkim2-fail'
      return {
        available: true,
        entries: Array.from({ length: dkim2 ? 2 : 20 }, (_, index) => ({
          id: `${event}-${index}`,
          timestamp: dkim2 && index === 0 ? '2026-01-01T10:00:00Z' : '2025-12-31T10:00:00Z',
          level: 'info',
          code: dkim2 ? 'smtp.dkim2-fail' : 'smtp.dkim-fail',
          category: 'smtp',
          details: [],
          details_omitted: false,
        })),
        next_cursor: null,
        pagination_limited: false,
      }
    })
    const view = await mount('/?tab=spam')
    try {
      await act(async () => button('DKIM failures').click())
      expect(api.serverLogs).toHaveBeenCalledTimes(2)
      const summaries = [...document.querySelectorAll('[role="dialog"] li details summary')]
      expect(summaries).toHaveLength(22)
      expect(summaries[0].textContent).toContain('DKIM2 signature verification failed')
      expect(summaries.at(-1)?.textContent).toContain('DKIM2 signature verification failed')
    } finally {
      await view.cleanup()
    }
  })

  it('reports genuinely empty logs separately from unchecked older entries', async () => {
    api.metricsReport.mockResolvedValue({
      kind: 'spam',
      source_state: { state: 'ok' },
      polled_at: overview.polled_at,
      queue_total: null,
      categories: [
        { name: 'ingested_ham', value: 0, sources: ['stalwart_message_ingest_ham_total'] },
      ],
    })
    api.serverLogs.mockResolvedValueOnce({
      available: true,
      entries: [],
      next_cursor: null,
      pagination_limited: false,
    })
    const view = await mount('/?tab=spam')
    try {
      await act(async () => button('Ingested ham').click())
      expect(document.querySelector('[role="dialog"]')?.textContent).toContain(
        'No matching events in the available log.',
      )
    } finally {
      await view.cleanup()
    }
  })

  it('marks older entries as unchecked when the newest page has no matches', async () => {
    api.metricsReport.mockResolvedValue({
      kind: 'spam',
      source_state: { state: 'ok' },
      polled_at: overview.polled_at,
      queue_total: null,
      categories: [
        { name: 'ingested_ham', value: 0, sources: ['stalwart_message_ingest_ham_total'] },
      ],
    })
    api.serverLogs.mockResolvedValueOnce({
      available: true,
      entries: [],
      next_cursor: 'older-cursor',
      pagination_limited: false,
    })
    const view = await mount('/?tab=spam')
    try {
      await act(async () => button('Ingested ham').click())
      const text = document.querySelector('[role="dialog"]')?.textContent ?? ''
      expect(text).toContain('The search did not cover the whole log.')
      expect(text).not.toContain('No matching events in the available log.')
    } finally {
      await view.cleanup()
    }
  })

  it('reports a log source failure instead of an empty list', async () => {
    api.metricsReport.mockResolvedValue({
      kind: 'spam',
      source_state: { state: 'ok' },
      polled_at: overview.polled_at,
      queue_total: null,
      categories: [
        { name: 'ingested_ham', value: 0, sources: ['stalwart_message_ingest_ham_total'] },
      ],
    })
    api.serverLogs.mockRejectedValue(new Error('log source down'))
    const view = await mount('/?tab=spam')
    try {
      await act(async () => button('Ingested ham').click())
      const dialog = document.querySelector('[role="dialog"]')!
      expect(dialog.textContent).toContain('Source unavailable')
      expect(dialog.textContent).toContain('The server log could not be read')
      expect(dialog.textContent).not.toContain('No matching events')
      expect(button('Retry')).not.toBeNull()
    } finally {
      await view.cleanup()
    }
  })

  it('separates native current blocks from cumulative blocked events', async () => {
    const view = await mount('/?tab=blocked')
    try {
      expect(api.blockedIps).toHaveBeenCalledTimes(1)
      expect(document.body.textContent).toContain('No blocked IP addresses')
      expect(document.body.textContent).toContain('Blocking events since server startup')
      expect(document.querySelector('[data-testid="report-ip_blocked"]')?.textContent).toBe('2')
    } finally {
      await view.cleanup()
    }
  })

  it('does not request protected block identities or logs for a dashboard observer', async () => {
    api.authMe.mockResolvedValue({
      ...me,
      role: 'observer',
      can_view_server: false,
      can_manage_server: false,
      can_run_server_actions: false,
    })
    const view = await mount('/')
    try {
      await openMetric('blocked')
      expect(document.querySelector('[role="dialog"]')?.textContent).toContain(
        'Server access is required',
      )
      expect(api.blockedIps).not.toHaveBeenCalled()
      expect(api.serverLogs).not.toHaveBeenCalled()
    } finally {
      await view.cleanup()
    }
  })

  it('loads the server IP-block tab without unrelated server settings', async () => {
    const view = await mount('/server?tab=blocked-ips')
    try {
      expect(api.blockedIps).toHaveBeenCalledTimes(1)
      expect(api.serverSettings).not.toHaveBeenCalled()
    } finally {
      await view.cleanup()
    }
  })
})

describe('server workspace', () => {
  it('retains unsaved values across tabs and failed refetch, then guards leaving the workspace', async () => {
    const view = await mount()
    try {
      await act(async () => {
        const input = document.getElementById('server-jmap-maxMethodCalls') as HTMLInputElement
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, '18')
        input.dispatchEvent(new Event('input', { bubbles: true }))
      })
      await act(async () => {
        await view.router.navigate({ to: '/server', search: { tab: 'actions' } })
      })
      await act(async () => {
        await view.router.navigate({ to: '/server', search: { tab: 'settings' } })
      })
      api.serverSettings.mockRejectedValueOnce(new Error('read failure'))
      await act(async () => button('Re-read stored settings').click())
      expect(
        (document.getElementById('server-jmap-maxMethodCalls') as HTMLInputElement).value,
      ).toBe('18')
      expect(document.body.textContent).toContain('Existing drafts are kept')
      await act(async () => {
        void view.router.navigate({ to: '/mailboxes' })
      })
      expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain(
        'Discard unsaved settings?',
      )
      await act(async () => button('Keep editing').click())
      expect(view.router.state.location.pathname).toBe('/server')
      await act(async () => {
        void view.router.navigate({ to: '/mailboxes' })
      })
      await act(async () => button('Discard and leave').click())
      expect(view.router.state.location.pathname).toBe('/mailboxes')
    } finally {
      await view.cleanup()
    }
  })

  it('fetches logs only on their tab and normalizes an unknown tab without issuing actions', async () => {
    const view = await mount('/server?tab=unknown')
    try {
      expect(document.querySelector('[role="tab"][data-state="active"]')?.textContent).toBe(
        'Settings',
      )
      expect(api.serverLogs).not.toHaveBeenCalled()
      await act(async () => {
        await view.router.navigate({ to: '/server', search: { tab: 'logs' } })
      })
      expect(api.serverLogs).toHaveBeenCalledOnce()
      expect(document.body.textContent).toContain('Search loaded entries')
      expect(document.body.textContent).toContain('Entries to load')
      expect(document.body.textContent).toContain('Older entries')
    } finally {
      await view.cleanup()
    }
  })

  it('does not fetch native data without current view permission', async () => {
    api.authMe.mockResolvedValue({ ...me, role: 'server-admin', can_view_server: false })
    const view = await mount()
    try {
      expect(view.router.state.location.pathname).toBe('/')
      expect(api.serverSettings).not.toHaveBeenCalled()
      expect(api.serverLogs).not.toHaveBeenCalled()
    } finally {
      await view.cleanup()
    }
  })
})
