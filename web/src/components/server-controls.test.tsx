// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterContextProvider,
} from '@tanstack/react-router'
import {
  QueryClient,
  QueryClientProvider,
  notifyManager,
  defaultScheduler,
} from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { SettingsSection } from '@/api/endpoints'
import { ServerSettingsEditor } from '@/components/server-settings'
import { ServerActions } from '@/components/server-actions'
import { ServerDiagnostics } from '@/components/server-diagnostics'
import { ServerLogs } from '@/components/server-logs'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'

const api = vi.hoisted(() => ({
  saveServerSettings: vi.fn(),
  runServerAction: vi.fn(),
  runServerDiagnostic: vi.fn(),
  serverLogs: vi.fn(),
}))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  ...api,
}))
const initial: SettingsSection = {
  section: 'jmap',
  changes: { maxRequestSize: 1234, maxConcurrentUploads: 4, maxMethodCalls: 16 },
}
beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  Element.prototype.scrollIntoView = vi.fn()
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  api.saveServerSettings.mockReset()
  api.runServerAction.mockReset().mockResolvedValue({ acknowledged: true })
  api.runServerDiagnostic.mockReset().mockResolvedValue({
    kind: 'spam',
    fixture: 'spam-basic',
    result: 'ham',
    score: 0,
    tag_count: 0,
    tag_scores: [],
    identity: 'PRIVATE_SENTINEL',
  })
  api.serverLogs.mockReset().mockResolvedValue({
    available: true,
    pagination_limited: false,
    entries: [],
    next_cursor: null,
  })
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
})
afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.unstubAllGlobals()
})

async function mount(canEdit = true, settings: SettingsSection = initial, logsActive = false) {
  const router = createRouter({ routeTree: createRootRoute(), history: createMemoryHistory() })
  const client = new QueryClient()
  const root = createRoot(document.body.appendChild(document.createElement('div')))
  const onSaved = vi.fn()
  const onDirtyChange = vi.fn()
  const onSettingsReloaded = vi.fn()
  const render = async (next = settings, reloadVersion = 0) =>
    act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <RouterContextProvider router={router}>
            <I18nProvider>
              <ServerSettingsEditor
                initial={next}
                canEdit={canEdit}
                onSaved={onSaved}
                onDirtyChange={onDirtyChange}
                reloadVersion={reloadVersion}
              />
              <ServerActions canRun={canEdit} onSettingsReloaded={onSettingsReloaded} />
              <ServerDiagnostics canRun={canEdit} />
              <ServerLogs active={logsActive} />
            </I18nProvider>
          </RouterContextProvider>
        </QueryClientProvider>,
      ),
    )
  await render()
  return {
    render,
    onSaved,
    onDirtyChange,
    onSettingsReloaded,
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
async function change(id: string, value: string) {
  await act(async () => {
    const input = document.getElementById(id) as HTMLInputElement
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('server settings controls', () => {
  it('sends only changed values and preserves drafts through a failed save and refreshed data', async () => {
    api.saveServerSettings.mockRejectedValueOnce(new Error('uncertain native response'))
    const view = await mount()
    try {
      expect(button('Save').disabled).toBe(true)
      await change('server-jmap-maxRequestSize', '2345')
      await act(async () => button('Save').click())
      expect(api.saveServerSettings).toHaveBeenCalledTimes(1)
      expect(api.saveServerSettings.mock.calls[0][0]).toEqual({
        section: 'jmap',
        changes: { maxRequestSize: 2345 },
      })
      expect(document.body.textContent).toContain('Your draft is kept')
      await view.render({
        ...initial,
        changes: { ...initial.changes, maxRequestSize: 2345, maxMethodCalls: 32 },
      })
      expect(
        (document.getElementById('server-jmap-maxRequestSize') as HTMLInputElement).value,
      ).toBe('2345')
      expect(
        (document.getElementById('server-jmap-maxMethodCalls') as HTMLInputElement).value,
      ).toBe('32')
      expect(button('Save').disabled).toBe(true)
      expect(api.saveServerSettings).toHaveBeenCalledTimes(1)
      expect(view.onSaved).not.toHaveBeenCalled()
    } finally {
      await view.cleanup()
    }
  })

  it('validates a field, discards locally and clears drafts only after acknowledged readback', async () => {
    const view = await mount()
    api.saveServerSettings.mockResolvedValue({
      settings: { ...initial, changes: { ...initial.changes, maxMethodCalls: 8 } },
      activation: 'pending_reload',
    })
    try {
      await change('server-jmap-maxMethodCalls', '7')
      expect(
        document.getElementById('server-jmap-maxMethodCalls')?.getAttribute('aria-invalid'),
      ).toBe('true')
      expect(button('Save').disabled).toBe(true)
      await act(async () => button('Discard draft').click())
      expect(
        (document.getElementById('server-jmap-maxMethodCalls') as HTMLInputElement).value,
      ).toBe('16')
      expect(api.saveServerSettings).not.toHaveBeenCalled()
      await change('server-jmap-maxMethodCalls', '8')
      await act(async () => button('Save').click())
      expect(view.onSaved).toHaveBeenCalledOnce()
      expect(view.onDirtyChange).toHaveBeenLastCalledWith('jmap', false)
      expect(document.body.textContent).toContain('Saved and read back. Reload settings')
      expect(button('Save').disabled).toBe(true)
      await view.render(initial, 1)
      expect(document.body.textContent).not.toContain('Saved and read back. Reload settings')
    } finally {
      await view.cleanup()
    }
  })

  it('edits the two parts of an optional rate and rejects a half-empty value', async () => {
    const view = await mount(true, {
      section: 'http',
      changes: { rateLimitAnonymous: { count: 2, period: 5000 } },
    })
    api.saveServerSettings.mockRejectedValue(new Error('test'))
    try {
      await change('server-http-rateLimitAnonymous-count', '')
      expect(button('Save').disabled).toBe(true)
      await change('server-http-rateLimitAnonymous-period', '')
      expect(button('Save').disabled).toBe(false)
      await act(async () => button('Save').click())
      expect(api.saveServerSettings.mock.calls[0][0]).toEqual({
        section: 'http',
        changes: { rateLimitAnonymous: null },
      })
    } finally {
      await view.cleanup()
    }
  })

  it.each(['en', 'ru'])(
    'renders localized controls without missing keys (%s)',
    async (language) => {
      localStorage.setItem(LANGUAGE_STORAGE_KEY, language)
      const view = await mount()
      try {
        expect(document.body.textContent).not.toMatch(
          /server\.(fields|sections|state|actions|sectionHints)\./,
        )
        expect(document.querySelector('form')?.querySelectorAll('label')).toHaveLength(3)
      } finally {
        await view.cleanup()
      }
    },
  )

  it('does not mutate with read-only capabilities, even through a submitted form', async () => {
    const view = await mount(false)
    try {
      expect(document.getElementById('server-jmap-maxRequestSize')?.matches(':disabled')).toBe(true)
      await act(async () =>
        document
          .querySelector('form')!
          .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
      )
      expect(button('Reload settings').disabled).toBe(true)
      expect(api.saveServerSettings).not.toHaveBeenCalled()
      expect(api.runServerAction).not.toHaveBeenCalled()
    } finally {
      await view.cleanup()
    }
  })
})

describe('explicit native actions', () => {
  it('requires confirmation, supports cancellation and sends once with no automatic retry', async () => {
    api.runServerAction.mockRejectedValue(new Error('uncertain'))
    const view = await mount()
    try {
      await act(async () => button('Pause delivery queue').click())
      expect(api.runServerAction).not.toHaveBeenCalled()
      expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain(
        'real queued mail',
      )
      await act(async () => button('Cancel').click())
      expect(api.runServerAction).not.toHaveBeenCalled()
      await act(async () => button('Pause delivery queue').click())
      await act(async () => button('Confirm').click())
      expect(api.runServerAction.mock.calls[0][0]).toBe('pause-mta-queue')
      expect(api.runServerAction).toHaveBeenCalledTimes(1)
      expect(document.body.textContent).toContain('The result is uncertain')
      expect(view.onSettingsReloaded).not.toHaveBeenCalled()
    } finally {
      await view.cleanup()
    }
  })

  it('invalidates displayed activation status only after settings reload acknowledgement', async () => {
    const view = await mount()
    try {
      for (const name of ['Clear negative caches', 'Reload settings']) {
        await act(async () => button(name).click())
        await act(async () => button('Confirm').click())
      }
      expect(api.runServerAction).toHaveBeenCalledTimes(2)
      expect(view.onSettingsReloaded).toHaveBeenCalledOnce()
    } finally {
      await view.cleanup()
    }
  })
})

describe('synthetic diagnostics and event logs', () => {
  it('runs no probe automatically, confirms a fixed fixture and renders only approved fields', async () => {
    const view = await mount()
    try {
      expect(api.runServerDiagnostic).not.toHaveBeenCalled()
      expect(api.serverLogs).not.toHaveBeenCalled()
      await act(async () => button('Run probe').click())
      expect(api.runServerDiagnostic).not.toHaveBeenCalled()
      await act(async () => button('Confirm').click())
      expect(api.runServerDiagnostic).toHaveBeenCalledTimes(1)
      expect(api.runServerDiagnostic.mock.calls[0][0]).toBe('spam-basic')
      expect(document.body.textContent).toContain('Not spam')
      expect(document.body.textContent).not.toContain('PRIVATE_SENTINEL')
    } finally {
      await view.cleanup()
    }
  })

  it('uses the single shared pager for native cursor pages and page size', async () => {
    api.serverLogs.mockImplementation(async ({ limit, cursor }) => ({
      available: true,
      pagination_limited: Boolean(cursor),
      next_cursor: cursor ? null : 'b',
      entries: cursor
        ? []
        : Array.from({ length: limit }, (_, index) => ({
            id: String(index),
            timestamp: '2026-01-01T00:00:00Z',
            level: 'warn',
            code: 'auth.failed',
            category: 'auth',
            details: [{ key: 'remoteIp', value: '192.0.2.1' }],
            details_omitted: false,
            raw: 'PRIVATE_SENTINEL',
          })),
    }))
    const view = await mount(true, initial, true)
    try {
      const pager = document.querySelector('[data-slot="pagination"]')!
      const navButton = (label: string) =>
        pager.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!
      const size = pager.querySelector<HTMLButtonElement>('[role="combobox"]')!
      expect(document.querySelectorAll('[data-slot="pagination"]')).toHaveLength(1)
      expect(size.textContent).toBe('25')
      expect(pager.textContent).not.toContain('total')
      expect(api.serverLogs.mock.calls[0][0]).toEqual({ limit: 25, cursor: undefined })
      expect(document.body.textContent).toContain('auth.failed')
      expect(document.body.textContent).not.toContain('PRIVATE_SENTINEL')
      await act(async () => navButton('Next').click())
      expect(api.serverLogs.mock.calls[1][0]).toEqual({ limit: 25, cursor: 'b' })
      expect(document.body.textContent).toContain('Cannot load the next page')
      expect(navButton('Page 2').getAttribute('aria-current')).toBe('page')
      expect(navButton('Next').disabled).toBe(true)
      expect(navButton('Previous').disabled).toBe(false)
      await act(async () => navButton('Page 1').click())
      expect(api.serverLogs).toHaveBeenLastCalledWith({ limit: 25, cursor: undefined })
      await act(async () => navButton('Page 2').click())
      await act(async () =>
        size.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true })),
      )
      const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(
        (item) => item.textContent === '50',
      )!
      await act(async () => option.click())
      expect(api.serverLogs).toHaveBeenLastCalledWith({ limit: 50, cursor: undefined })
      expect(navButton('Page 1').getAttribute('aria-current')).toBe('page')
      expect(document.querySelectorAll('tbody time')).toHaveLength(50)
      expect(document.querySelectorAll('[data-slot="pagination"]')).toHaveLength(1)
    } finally {
      await view.cleanup()
    }
  })

  it('does not disguise unavailable logs as an empty result or retry automatically', async () => {
    api.serverLogs.mockRejectedValue(new Error('PRIVATE_SENTINEL'))
    const view = await mount(true, initial, true)
    try {
      expect(api.serverLogs).toHaveBeenCalledTimes(1)
      expect(document.body.textContent).toContain('Could not load the event log')
      expect(document.body.textContent).not.toContain('No events on this page')
      expect(document.body.textContent).not.toContain('PRIVATE_SENTINEL')
    } finally {
      await view.cleanup()
    }
  })

  it.each([
    [
      'en',
      'Sign-in failed',
      'Details',
      'Account',
      'Cause / Reason',
      'Some details could not be displayed safely.',
    ],
    [
      'ru',
      'Неудачный вход',
      'Подробности',
      'Учетная запись',
      'Причина ошибки / Причина',
      'Часть подробностей нельзя показать безопасно.',
    ],
  ])(
    'renders event identities and named details in %s without interpreting markup',
    async (language, title, open, account, cause, omitted) => {
      localStorage.setItem(LANGUAGE_STORAGE_KEY, language)
      api.serverLogs.mockResolvedValue({
        available: true,
        pagination_limited: false,
        next_cursor: null,
        entries: [
          {
            id: 'b',
            timestamp: '2026-01-01T00:00:00Z',
            level: 'warn',
            code: 'auth.failed',
            category: 'auth',
            details: [
              { key: 'spanId', value: '123' },
              { key: 'accountName', value: 'user@example.com' },
              { key: 'remoteIp', value: '192.0.2.1' },
              { key: 'reason', value: 'Invalid credentials' },
              { key: 'causedBy', value: 'auth.token-expired' },
              { key: 'causedBy.reason', value: 'Account disabled' },
              { key: 'mailboxName', value: '<img src=x onerror=alert(1)>' },
              { key: 'size', value: '2048' },
            ],
            details_omitted: true,
          },
        ],
      })
      const view = await mount(true, initial, true)
      try {
        expect(document.body.textContent).toContain(title)
        expect(document.body.textContent).toContain('user@example.com')
        expect(document.body.textContent).toContain('192.0.2.1')
        const trigger = [...document.querySelectorAll<HTMLButtonElement>('tbody button')].find(
          (item) => item.textContent === open,
        )!
        await act(async () => trigger.click())
        const dialog = document.querySelector('[role="dialog"]')!
        expect(dialog.textContent).toContain(title)
        expect(dialog.textContent).toContain('auth.failed')
        expect(dialog.textContent).toContain(account)
        expect(dialog.textContent).toContain(cause)
        expect(dialog.textContent).toContain('Account disabled')
        expect(dialog.textContent).toContain(
          language === 'ru'
            ? 'Срок токена истек (auth.token-expired)'
            : 'Token expired (auth.token-expired)',
        )
        expect(dialog.textContent).toContain('Invalid credentials')
        expect(dialog.textContent).toContain('2.0 KiB')
        expect(dialog.textContent).toContain(omitted)
        expect(dialog.querySelector('img')).toBeNull()
        expect(dialog.textContent).toContain('<img src=x onerror=alert(1)>')
        expect(dialog.textContent).not.toMatch(/server\.logs\./)
        await act(async () => dialog.querySelector<HTMLButtonElement>('button')!.click())
        expect(document.querySelector('[role="dialog"]')).toBeNull()
        await act(async () => {
          await vi.waitFor(() => expect(document.activeElement).toBe(trigger))
        })
      } finally {
        await view.cleanup()
      }
    },
  )

  it('keeps an untranslated native event code and shows missing details honestly', async () => {
    api.serverLogs.mockResolvedValue({
      available: true,
      pagination_limited: false,
      next_cursor: null,
      entries: [
        {
          id: 'b',
          timestamp: '2026-01-01T00:00:00Z',
          level: 'info',
          code: 'store.data-iterate',
          category: 'store',
          details: [],
          details_omitted: false,
        },
      ],
    })
    const view = await mount(true, initial, true)
    try {
      expect(document.body.textContent?.split('store.data-iterate')).toHaveLength(2)
      await act(async () => document.querySelector<HTMLButtonElement>('tbody button')!.click())
      const dialog = document.querySelector('[role="dialog"]')!
      expect(dialog.textContent).toContain('store.data-iterate')
      expect(dialog.textContent).toContain('No additional details for this event')
      expect(dialog.textContent).not.toContain('Some details could not be displayed safely')
    } finally {
      await view.cleanup()
    }
  })

  it.each([
    ['en', 'Token expired', 'Credentials expired'],
    ['ru', 'Срок токена истек', 'Срок учетных данных истек'],
  ])('names native authentication expiry events in %s', async (language, token, credential) => {
    localStorage.setItem(LANGUAGE_STORAGE_KEY, language)
    api.serverLogs.mockResolvedValue({
      available: true,
      pagination_limited: false,
      next_cursor: null,
      entries: ['auth.token-expired', 'auth.credential-expired'].map((code, i) => ({
        id: String(i + 1),
        timestamp: '2026-01-01T00:00:00Z',
        level: 'warn',
        code,
        category: 'auth',
        details: [],
        details_omitted: false,
      })),
    })
    const view = await mount(true, initial, true)
    try {
      expect(document.body.textContent).toContain(token)
      expect(document.body.textContent).toContain(credential)
      expect(document.body.textContent).toContain('auth.token-expired')
      expect(document.body.textContent).toContain('auth.credential-expired')
    } finally {
      await view.cleanup()
    }
  })
})
