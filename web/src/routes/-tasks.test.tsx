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

import { ApiError } from '@/api/client'
import type {
  IndexQueueList,
  MailReportList,
  MailReportSourceView,
  TaskList,
  TaskView,
} from '@/api/endpoints'
import { I18nProvider } from '@/i18n/provider'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { generateCsv } from '@/lib/csv-export'
import { routeTree } from '@/routeTree.gen'

const api = vi.hoisted(() => ({
  tasks: vi.fn(),
  tasksIndex: vi.fn(),
  tasksReports: vi.fn(),
  rescheduleTask: vi.fn(),
  rescheduleReport: vi.fn(),
  deleteIncomingReport: vi.fn(),
  canManageServer: vi.fn(),
}))

vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  authMe: () =>
    Promise.resolve({
      csrf_token: 'token',
      can_manage: true,
      can_manage_branding: true,
      can_manage_mail: true,
      can_manage_queue: true,
      can_manage_rules: true,
      can_manage_server: api.canManageServer(),
      can_manage_spam: true,
      can_manage_users: true,
      can_read_mail: true,
      can_run_diagnostics: true,
      can_run_server_actions: true,
      can_view_audit: true,
      can_view_metrics: true,
      can_view_queue: true,
      can_view_rules: true,
      can_view_server: true,
      can_view_spam: true,
      login: 'admin',
      name: 'Admin',
      role: api.canManageServer() ? 'admin' : 'observer',
      user_id: 1,
    }),
  tasks: () => api.tasks(),
  tasksIndex: () => api.tasksIndex(),
  tasksReports: (source?: unknown) => api.tasksReports(source),
  rescheduleTask: (...args: unknown[]) => api.rescheduleTask(...args),
  rescheduleReport: (...args: unknown[]) => api.rescheduleReport(...args),
  deleteIncomingReport: (...args: unknown[]) => api.deleteIncomingReport(...args),
}))

const emptyTasks: TaskList = { total: 0, items: [] }
const emptyIndex: IndexQueueList = { items: [] }
const emptyReportSources: MailReportSourceView[] = [
  { kind: 'dmarc', direction: 'received', total: 0, returned: 0, bounded: false, state: 'empty' },
  { kind: 'tls', direction: 'received', total: 0, returned: 0, bounded: false, state: 'empty' },
  { kind: 'dmarc', direction: 'outgoing', total: 0, returned: 0, bounded: false, state: 'empty' },
  { kind: 'tls', direction: 'outgoing', total: 0, returned: 0, bounded: false, state: 'empty' },
  { kind: 'arf', direction: 'received', total: 0, returned: 0, bounded: false, state: 'empty' },
]
const emptyReports: MailReportList = { total: 0, items: [], sources: emptyReportSources }

const populatedTasks: TaskList = {
  total: 1,
  items: [
    {
      id: 'b',
      kind: 'DmarcReportWindow',
      state: 'retry',
      created_at: '2026-01-01T00:00:00Z',
      due_at: '2026-01-02T00:05:00Z',
      attempt: 3,
      failed_at: '2026-01-01T01:00:00Z',
      window_end: '2026-01-02T00:00:00Z',
    },
  ],
}

const storeTask: TaskView = {
  id: 's',
  kind: 'StoreMaintenance',
  state: 'pending',
  created_at: '2025-12-01T00:00:00Z',
  due_at: '2030-01-01T00:00:00Z',
  attempt: null,
  failed_at: null,
  window_end: null,
}

const failedStoreTask: TaskView = {
  ...storeTask,
  id: 'f',
  state: 'failed',
}

const mixedTasks: TaskList = {
  total: 3,
  items: [storeTask, failedStoreTask, populatedTasks.items[0]],
}

const populatedIndex: IndexQueueList = {
  items: [
    {
      id: 'c',
      index: 'email',
      partition: 0,
      queued_updates: 4,
      queued_deletions: 1,
      state: 'failed',
      retry_at: '2026-01-02T00:00:00Z',
    },
  ],
}

const populatedReports: MailReportList = {
  total: 1,
  sources: [
    { kind: 'dmarc', direction: 'received', total: 1, returned: 1, bounded: false, state: 'ready' },
  ],
  items: [
    {
      id: 'd',
      kind: 'dmarc',
      direction: 'received',
      domain: 'example.com',
      domains: [],
      organization: 'Example Reports',
      report_id: 'report-1',
      period_start: '2025-12-31T00:00:00Z',
      period_end: '2026-01-01T00:00:00Z',
      stored_at: '2026-01-01T00:00:00Z',
      due_at: '2026-01-31T00:00:00Z',
      record_count: 1,
      policy_count: null,
      successful_sessions: null,
      failed_sessions: null,
      summary_available: true,
    },
  ],
}

const outgoingReport = {
  ...populatedReports.items[0],
  id: 'out',
  kind: 'tls',
  direction: 'outgoing',
  due_at: '2030-01-01T00:00:00Z',
} as const

const mixedReports: MailReportList = {
  total: 2,
  sources: [
    ...populatedReports.sources,
    { kind: 'tls', direction: 'outgoing', total: 1, returned: 1, bounded: false, state: 'ready' },
  ],
  items: [...populatedReports.items, outgoingReport],
}

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  api.tasks.mockReset()
  api.tasksIndex.mockReset()
  api.tasksReports.mockReset()
  api.rescheduleTask.mockReset()
  api.rescheduleReport.mockReset()
  api.deleteIncomingReport.mockReset()
  api.canManageServer.mockReset().mockReturnValue(true)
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

async function mount(path = '/tasks') {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } })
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
  await act(async () => {})
  return { client, container, root, router }
}

function dialog(): HTMLElement | null {
  return document.querySelector('[role="alertdialog"]')
}

function buttonByText(root: ParentNode, label: string): HTMLButtonElement | undefined {
  return [...root.querySelectorAll('button')].find(
    (element) => element.textContent?.trim() === label,
  ) as HTMLButtonElement | undefined
}

async function setInputValue(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set
  await act(async () => {
    setter?.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('Tasks and reports page', () => {
  it('opens ARF directly and shows a bounded metadata page without body summary columns', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue({
      total: 30,
      sources: [
        {
          kind: 'arf',
          direction: 'received',
          total: 30,
          returned: 1,
          bounded: true,
          state: 'ready',
        },
      ],
      items: [
        {
          id: 'a',
          kind: 'arf',
          direction: 'received',
          domains: [],
          stored_at: '2026-01-01T00:00:00Z',
          due_at: '2026-01-31T00:00:00Z',
          summary_available: false,
        },
      ],
    } satisfies MailReportList)
    const { client, container, root } = await mount('/tasks?source=arf')
    try {
      expect(api.tasksReports).toHaveBeenLastCalledWith('arf')
      expect(container.textContent).toContain('Showing 1 of 30 ARF reports (Received).')
      const reportTable = Array.from(container.querySelectorAll('table')).at(-1)!
      const headings = [...reportTable.querySelectorAll('thead th')].map((cell) => cell.textContent)
      expect(headings.join(' ')).toMatch(/Report.*Received.*Expires/)
      expect(headings).toHaveLength(3)
      expect(reportTable.querySelector('tbody tr')?.firstElementChild?.textContent).toContain('ARF')
      expect(buttonByText(container, 'Delete report')).toBeUndefined()
      expect(container.textContent).not.toContain('Some report summaries could not be read')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('keeps DMARC visible when ARF is unavailable and omits the combined count', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue({
      ...populatedReports,
      total: null,
      sources: [
        ...populatedReports.sources,
        {
          kind: 'arf',
          direction: 'received',
          total: null,
          returned: 0,
          bounded: false,
          state: 'unavailable',
        },
      ],
    } satisfies MailReportList)
    const { client, container, root } = await mount()
    try {
      expect(container.textContent).toContain('Example Reports')
      expect(container.querySelector('[role="alert"]')?.textContent).toContain(
        'ARF reports could not be read.',
      )
      expect(container.textContent).not.toContain('1 reports')
      expect(container.textContent).not.toContain('No reports.')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('does not present a failed ARF-only read as an empty inventory', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockRejectedValue(new ApiError(502, 'stalwart.unavailable', 'native detail'))
    const { client, container, root } = await mount('/tasks?source=arf')
    try {
      expect(api.tasksReports).toHaveBeenLastCalledWith('arf')
      expect(container.querySelector('[role="alert"]')).not.toBeNull()
      expect(container.textContent).not.toContain('No ARF reports.')
      expect(container.textContent).not.toContain('0 reports')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('shows all three empty states', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue(emptyReports)
    const { client, container, root } = await mount()
    try {
      expect(container.textContent).toContain('No background tasks.')
      expect(container.textContent).toContain('No index queue activity.')
      expect(container.textContent).toContain('No reports.')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('renders typed task, index and report rows without native addresses', async () => {
    api.tasks.mockResolvedValue(populatedTasks)
    api.tasksIndex.mockResolvedValue(populatedIndex)
    api.tasksReports.mockResolvedValue(populatedReports)
    const { client, container, root } = await mount()
    try {
      expect(container.textContent).toContain('DmarcReportWindow')
      expect(container.textContent).toContain('Queued updates')
      expect(container.textContent).toContain('example.com')
      expect(container.textContent).toContain('Example Reports')
      expect(container.textContent).not.toContain('reports@example.net')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('keeps private native values out of the table and export projection', async () => {
    const sensitiveTask = {
      ...populatedTasks.items[0],
      failure_reason: 'SMTP relay rejected sender@example.net from 192.0.2.77',
    } as TaskView
    const sensitiveIndex = {
      id: 'c',
      index: 'email',
      partition: 0,
      queued_updates: 4,
      queued_deletions: 1,
      state: 'failed' as const,
      retry_at: '2026-01-02T00:00:00Z',
      reason: 'index worker failed for user@example.org at 198.51.100.7',
    } as unknown as IndexQueueList['items'][number]
    const sensitiveReport = {
      ...populatedReports.items[0],
      from: 'reports@example.net',
      to: ['dmarc@example.com'],
      records: [{ sourceIp: '192.0.2.10', envelopeFrom: 'sender@example.com' }],
    }
    api.tasks.mockResolvedValue({ total: 1, items: [sensitiveTask] })
    api.tasksIndex.mockResolvedValue({ items: [sensitiveIndex] })
    api.tasksReports.mockResolvedValue({
      total: 1,
      sources: [
        {
          kind: 'dmarc',
          direction: 'received',
          total: 1,
          returned: 1,
          bounded: false,
          state: 'ready',
        },
      ],
      items: [sensitiveReport],
    })
    const { client, container, root } = await mount()
    try {
      const rendered = container.textContent ?? ''
      for (const secret of [
        'sender@example.net',
        '192.0.2.77',
        'SMTP relay rejected',
        'user@example.org',
        '198.51.100.7',
        'index worker failed',
        'reports@example.net',
        'dmarc@example.com',
        '192.0.2.10',
        'sender@example.com',
      ]) {
        expect(rendered).not.toContain(secret)
      }
      const taskCsv = generateCsv(
        [sensitiveTask],
        [
          { id: 'kind', header: 'Task' },
          { id: 'state', header: 'State' },
          { id: 'created_at', header: 'Created' },
          { id: 'due_at', header: 'Due' },
          { id: 'attempt', header: 'Attempt' },
          { id: 'failed_at', header: 'Failed' },
          { id: 'window_end', header: 'Window end' },
        ],
      )
      const reportCsv = generateCsv(
        [sensitiveReport],
        [
          { id: 'kind', header: 'Report' },
          { id: 'direction', header: 'Direction' },
          { id: 'domain', header: 'Domain' },
          { id: 'organization', header: 'Organisation' },
          { id: 'period_start', header: 'Period start' },
          { id: 'period_end', header: 'Period end' },
          { id: 'stored_at', header: 'Stored' },
          { id: 'due_at', header: 'Due' },
          { id: 'record_count', header: 'Records' },
          { id: 'policy_count', header: 'Policies' },
          { id: 'successful_sessions', header: 'Successful sessions' },
          { id: 'failed_sessions', header: 'Failed sessions' },
        ],
      )
      for (const csv of [taskCsv, reportCsv]) {
        for (const secret of [
          'sender@example.net',
          '192.0.2.77',
          'SMTP relay rejected',
          'reports@example.net',
          'dmarc@example.com',
          '192.0.2.10',
          'sender@example.com',
        ]) {
          expect(csv).not.toContain(secret)
        }
      }
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('shows a metadata-only report without claiming a read summary', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue({
      total: 1,
      sources: [
        {
          kind: 'tls',
          direction: 'outgoing',
          total: 1,
          returned: 1,
          bounded: false,
          state: 'ready',
        },
      ],
      items: [
        {
          id: 'e',
          kind: 'tls',
          direction: 'outgoing',
          domain: 'example.com',
          domains: [],
          organization: null,
          report_id: null,
          period_start: null,
          period_end: null,
          stored_at: '2026-01-01T00:00:00Z',
          due_at: '2026-01-02T00:00:00Z',
          record_count: null,
          policy_count: null,
          successful_sessions: null,
          failed_sessions: null,
          summary_available: false,
        },
      ],
    })
    const { client, container, root } = await mount()
    try {
      expect(container.textContent).toContain(
        'Some report summaries could not be read; their metadata is shown.',
      )
      expect(container.textContent).toContain('example.com')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('offers reschedule only for a StoreMaintenance task', async () => {
    api.tasks.mockResolvedValue(mixedTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue(emptyReports)
    const { client, container, root } = await mount()
    try {
      const buttons = [...container.querySelectorAll('button')].filter(
        (button) => button.textContent?.trim() === 'Reschedule',
      )
      expect(buttons).toHaveLength(1)
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('confirms the exact StoreMaintenance target, locks and sends an ISO time', async () => {
    let finish!: (task: TaskView) => void
    api.rescheduleTask.mockImplementation(
      () =>
        new Promise<TaskView>((resolve) => {
          finish = resolve
        }),
    )
    api.tasks.mockResolvedValue(mixedTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue(emptyReports)
    const { client, container, root } = await mount()
    try {
      await act(async () => buttonByText(container, 'Reschedule')!.click())
      const d = dialog()!
      expect(d.textContent).toContain('Reschedule StoreMaintenance?')
      expect(d.textContent).toContain('StoreMaintenance (s)')
      const input = d.querySelector<HTMLInputElement>('#task-reschedule-at')!
      await setInputValue(input, '2031-01-01T12:00')
      const action = buttonByText(d, 'Reschedule')!
      await act(async () => action.click())
      expect(api.rescheduleTask).toHaveBeenCalledExactlyOnceWith(
        's',
        storeTask,
        new Date('2031-01-01T12:00').toISOString(),
      )
      await act(async () => action.click())
      expect(api.rescheduleTask).toHaveBeenCalledTimes(1)
      expect(action.disabled).toBe(true)
      await act(async () => finish({ ...storeTask, due_at: '2031-01-01T12:00:00Z' }))
      expect(dialog()).toBeNull()
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('rejects a past reschedule time before submitting', async () => {
    api.tasks.mockResolvedValue(mixedTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue(emptyReports)
    const { client, container, root } = await mount()
    try {
      const trigger = buttonByText(container, 'Reschedule')!
      await act(async () => trigger.click())
      const d = dialog()!
      const input = d.querySelector<HTMLInputElement>('#task-reschedule-at')!
      const action = buttonByText(d, 'Reschedule')!
      await setInputValue(input, '2000-01-01T12:00')
      expect(action.disabled).toBe(true)
      await act(async () => buttonByText(d, 'Cancel')!.click())
      await vi.waitFor(() => expect(document.activeElement).toBe(trigger))
      expect(api.rescheduleTask).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('reschedules only an outgoing report and refreshes the report and task inventories', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue(mixedReports)
    api.rescheduleReport.mockResolvedValue(undefined)
    const { client, container, root } = await mount()
    try {
      const buttons = [...container.querySelectorAll('button')].filter(
        (button) => button.textContent?.trim() === 'Reschedule delivery',
      )
      expect(buttons).toHaveLength(1)
      await act(async () => buttons[0].click())
      const d = dialog()!
      expect(d.textContent).toContain('Reschedule TLS report delivery?')
      expect(d.textContent).toContain('(out)')
      const input = d.querySelector<HTMLInputElement>('#task-reschedule-at')!
      await setInputValue(input, '2031-01-01T12:00')
      await act(async () => buttonByText(d, 'Reschedule delivery')!.click())
      expect(api.rescheduleReport).toHaveBeenCalledExactlyOnceWith(
        outgoingReport,
        new Date('2031-01-01T12:00').toISOString(),
      )
      expect(api.rescheduleTask).not.toHaveBeenCalled()
      expect(api.tasksReports).toHaveBeenCalledTimes(2)
      expect(api.tasks).toHaveBeenCalledTimes(2)
      expect(dialog()).toBeNull()
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('deletes only a selected incoming report after confirmation and refreshes the inventory', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue(mixedReports)
    api.deleteIncomingReport.mockResolvedValue(undefined)
    const { client, container, root } = await mount()
    try {
      const buttons = [...container.querySelectorAll('button')].filter(
        (button) => button.textContent?.trim() === 'Delete report',
      )
      expect(buttons).toHaveLength(1)
      await act(async () => buttons[0].click())
      const d = dialog()!
      expect(d.textContent).toContain('Delete DMARC report?')
      expect(d.textContent).toContain('(d)')
      await act(async () => {
        const confirm = buttonByText(d, 'Delete')!
        confirm.click()
        confirm.click()
      })
      expect(api.deleteIncomingReport).toHaveBeenCalledExactlyOnceWith(populatedReports.items[0])
      expect(api.rescheduleReport).not.toHaveBeenCalled()
      expect(api.tasksReports).toHaveBeenCalledTimes(2)
      expect(dialog()).toBeNull()
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('keeps the report and forces a fresh read after an unconfirmed delete', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue(mixedReports)
    api.deleteIncomingReport.mockRejectedValue(
      new ApiError(409, 'tasks.reports.delete_unconfirmed', 'private native detail'),
    )
    const { client, container, root } = await mount()
    try {
      await act(async () => buttonByText(container, 'Delete report')!.click())
      const d = dialog()!
      await act(async () => buttonByText(d, 'Delete')!.click())
      expect(api.deleteIncomingReport).toHaveBeenCalledExactlyOnceWith(populatedReports.items[0])
      expect(api.tasksReports).toHaveBeenCalledTimes(2)
      expect(dialog()).toBeNull()
      expect(container.textContent).not.toContain('private native detail')
      expect(container.textContent).toContain('Example Reports')
      expect(buttonByText(container, 'Delete report')).toBeDefined()
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it.each([0, 500])(
    'locks deletion after an ambiguous response (%i) until a fresh read',
    async (status) => {
      api.tasks.mockResolvedValue(emptyTasks)
      api.tasksIndex.mockResolvedValue(emptyIndex)
      api.tasksReports
        .mockResolvedValueOnce(mixedReports)
        .mockRejectedValueOnce(new Error('inventory read failed'))
        .mockResolvedValueOnce(mixedReports)
      api.deleteIncomingReport.mockRejectedValue(new ApiError(status, 'internal', 'private detail'))
      const { client, container, root } = await mount()
      try {
        await act(async () => buttonByText(container, 'Delete report')!.click())
        await act(async () => buttonByText(dialog()!, 'Delete')!.click())
        expect(dialog()).toBeNull()
        expect(container.textContent).toContain(
          'Refresh the report list to verify the selected report before trying again.',
        )
        expect(buttonByText(container, 'Delete report')).toBeUndefined()
        expect(api.deleteIncomingReport).toHaveBeenCalledTimes(1)
        await act(async () => buttonByText(container, 'Retry')!.click())
        expect(buttonByText(container, 'Delete report')?.disabled).toBe(false)
        expect(api.deleteIncomingReport).toHaveBeenCalledTimes(1)
        expect(container.textContent).not.toContain('private detail')
      } finally {
        await act(async () => root.unmount())
        client.clear()
      }
    },
  )

  it('does not unlock deletion from cached All rows after a DMARC refresh fails', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.deleteIncomingReport.mockRejectedValue(new ApiError(500, 'internal', 'private detail'))
    let dmarcReads = 0
    let allReads = 0
    let failDmarc!: (error: Error) => void
    const pendingDmarc = new Promise<MailReportList>((_, reject) => {
      failDmarc = reject
    })
    const pendingAll = new Promise<MailReportList>(() => {})
    api.tasksReports.mockImplementation((source) => {
      if (source === 'dmarc') {
        return ++dmarcReads === 1 ? Promise.resolve(populatedReports) : pendingDmarc
      }
      return ++allReads === 2 ? pendingAll : Promise.resolve(mixedReports)
    })
    const { client, container, root, router } = await mount()
    try {
      await act(async () => router.navigate({ to: '/tasks', search: { source: 'dmarc' } }))
      await act(async () => buttonByText(container, 'Delete report')!.click())
      await act(async () => buttonByText(dialog()!, 'Delete')!.click())
      expect(dmarcReads).toBe(2)
      await act(async () => router.navigate({ to: '/tasks', search: { source: undefined } }))
      expect(allReads).toBe(2)
      await act(async () => failDmarc(new Error('DMARC inventory read failed')))
      expect(buttonByText(container, 'Delete report')?.disabled).toBe(true)
      expect(container.textContent).toContain(
        'Refresh the report list to verify the selected report before trying again.',
      )
      expect(api.deleteIncomingReport).toHaveBeenCalledTimes(1)
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('does not unlock deletion when a retry is repeated or canceled', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.deleteIncomingReport.mockRejectedValue(new ApiError(500, 'internal', 'private detail'))
    let finishReplacement!: (value: MailReportList) => void
    const replacement = new Promise<MailReportList>((resolve) => {
      finishReplacement = resolve
    })
    api.tasksReports
      .mockResolvedValueOnce(mixedReports)
      .mockRejectedValueOnce(new Error('inventory read failed'))
      .mockReturnValueOnce(new Promise<MailReportList>(() => {}))
      .mockReturnValueOnce(replacement)
    const { client, container, root } = await mount()
    const instruction = 'Refresh the report list to verify the selected report before trying again.'
    try {
      await act(async () => buttonByText(container, 'Delete report')!.click())
      await act(async () => buttonByText(dialog()!, 'Delete')!.click())
      const retry = buttonByText(container, 'Retry')!
      await act(async () => retry.click())
      await act(async () => retry.click())
      expect(api.tasksReports).toHaveBeenCalledTimes(3)

      await act(async () =>
        client.cancelQueries({ queryKey: ['tasks', 'reports', 'all'], exact: true }),
      )
      expect(container.textContent).toContain(instruction)
      await act(async () => buttonByText(container, 'Retry')!.click())
      expect(api.tasksReports).toHaveBeenCalledTimes(4)
      expect(container.textContent).toContain(instruction)
      await act(async () => finishReplacement(mixedReports))
      expect(container.textContent).not.toContain(instruction)
      expect(buttonByText(container, 'Delete report')?.disabled).toBe(false)
      expect(api.deleteIncomingReport).toHaveBeenCalledTimes(1)
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('shows no scheduling actions to a read-only role', async () => {
    api.canManageServer.mockReturnValue(false)
    api.tasks.mockResolvedValue(mixedTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue(mixedReports)
    const { client, container, root } = await mount()
    try {
      expect(container.textContent).toContain('StoreMaintenance')
      expect(container.textContent).toContain('TLS')
      expect(buttonByText(container, 'Reschedule')).toBeUndefined()
      expect(buttonByText(container, 'Reschedule delivery')).toBeUndefined()
      expect(buttonByText(container, 'Delete report')).toBeUndefined()
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  async function expectFreshRead(code: string, message: string, status: number) {
    api.rescheduleTask.mockRejectedValue(new ApiError(status, code, 'private native detail'))
    api.tasks
      .mockResolvedValueOnce(mixedTasks)
      .mockRejectedValueOnce(new Error('refresh failed'))
      .mockResolvedValueOnce(mixedTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue(emptyReports)
    const { client, container, root } = await mount()
    try {
      await act(async () => buttonByText(container, 'Reschedule')!.click())
      const d = dialog()!
      const input = d.querySelector<HTMLInputElement>('#task-reschedule-at')!
      await setInputValue(input, '2031-01-01T12:00')
      await act(async () => buttonByText(d, 'Reschedule')!.click())
      expect(container.textContent).toContain(message)
      expect(container.textContent).toContain(
        'This task changed or its outcome is uncertain. Refresh the task list before acting again.',
      )
      expect(buttonByText(container.querySelector('tbody')!, 'Reschedule')!.disabled).toBe(true)
      expect(container.textContent).not.toContain('private native detail')
      await act(async () => buttonByText(container, 'Refresh')!.click())
      expect(container.textContent).not.toContain(
        'This task changed or its outcome is uncertain. Refresh the task list before acting again.',
      )
      expect(buttonByText(container.querySelector('tbody')!, 'Reschedule')!.disabled).toBe(false)
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  }

  it('locks and forces a fresh read after a stale reschedule', async () => {
    await expectFreshRead(
      'tasks.stale',
      'The selected item changed or no longer exists. Refresh before trying again.',
      409,
    )
  })

  it('locks and forces a fresh read after a transport failure', async () => {
    await expectFreshRead('stalwart.unavailable', 'The mail server is unavailable.', 502)
  })

  it('locks and forces a fresh read after an unconfirmed reschedule', async () => {
    await expectFreshRead(
      'tasks.reschedule_unconfirmed',
      'Stalwart accepted the request, but the new time could not be verified. Refresh before retrying.',
      409,
    )
  })

  it('distinguishes an unknown TLS session count from an observed zero', async () => {
    api.tasks.mockResolvedValue(emptyTasks)
    api.tasksIndex.mockResolvedValue(emptyIndex)
    api.tasksReports.mockResolvedValue({
      total: 1,
      sources: [
        {
          kind: 'tls',
          direction: 'received',
          total: 1,
          returned: 1,
          bounded: false,
          state: 'ready',
        },
      ],
      items: [
        {
          ...populatedReports.items[0],
          kind: 'tls',
          record_count: null,
          policy_count: 1,
          successful_sessions: null,
          failed_sessions: 0,
        },
      ],
    })
    const { client, container, root } = await mount()
    try {
      expect(container.textContent).toContain('— / 0')
      expect(container.textContent).not.toContain('0 / 0')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })
})
