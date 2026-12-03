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

import type { Me, SpamSettings } from '@/api/endpoints'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const api = vi.hoisted(() => ({
  authMe: vi.fn(),
  spamSettings: vi.fn(),
  spamRules: vi.fn(),
  spamTags: vi.fn(),
  spamDnsbl: vi.fn(),
  spamFileExtensions: vi.fn(),
  spamClassifier: vi.fn(),
  spamPyzor: vi.fn(),
  spamLlm: vi.fn(),
}))

vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  authMe: () => api.authMe(),
  spamSettings: () => api.spamSettings(),
  spamRules: () => api.spamRules(),
  spamTags: () => api.spamTags(),
  spamDnsbl: () => api.spamDnsbl(),
  spamFileExtensions: () => api.spamFileExtensions(),
  spamClassifier: () => api.spamClassifier(),
  spamPyzor: () => api.spamPyzor(),
  spamLlm: () => api.spamLlm(),
}))

const defaults: SpamSettings = {
  enable: true,
  trust_contacts: false,
  trust_replies: false,
  greylist_for_ms: null,
  score_spam: 5,
  score_reject: 10,
  score_discard: 15,
  spam_filter_rules_url: null,
}

const me: Me = {
  user_id: 1,
  role: 'observer',
  can_manage_users: false,
  can_view_server: false,
  can_manage_server: false,
  can_run_server_actions: false,
  can_run_diagnostics: false,
  can_view_queue: true,
  can_manage_queue: false,
  can_view_rules: true,
  can_manage_rules: false,
  can_manage_branding: false,
  can_manage: false,
  can_manage_spam: false,
  can_read_mail: false,
  can_manage_mail: false,
  can_view_audit: false,
  can_view_metrics: false,
  can_view_spam: true,
  csrf_token: 'token',
  login: 'reader',
  name: 'Reader',
}

beforeEach(() => {
  // Radix measures editor switches; jsdom has no layout observer.
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  notifyManager.setScheduler(queueMicrotask)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  api.authMe.mockReset().mockResolvedValue(me)
  api.spamSettings
    .mockReset()
    .mockResolvedValue({ configured: false, native_defaults: defaults, settings: null })
  api.spamRules.mockReset().mockResolvedValue([])
  api.spamTags.mockReset().mockResolvedValue([])
  api.spamDnsbl.mockReset().mockResolvedValue({ configured: false, servers: [] })
  api.spamFileExtensions.mockReset().mockResolvedValue([])
  api.spamClassifier.mockReset().mockResolvedValue({ configured: false, settings: null })
  api.spamPyzor.mockReset().mockResolvedValue({ configured: false, settings: null })
  api.spamLlm.mockReset().mockResolvedValue({ configured: false, enabled: false })
})

afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.unstubAllGlobals()
})

async function mount(entry: string) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  })
  const router = createRouter({
    routeTree,
    history: createMemoryHistory({ initialEntries: [entry] }),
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
  return {
    container,
    router,
    cleanup: async () => {
      await act(async () => root.unmount())
      client.clear()
    },
  }
}

function tab(container: HTMLElement, name: string): HTMLButtonElement {
  const found = [...container.querySelectorAll<HTMLButtonElement>('[role="tab"]')].find(
    (element) => element.textContent?.trim() === name,
  )
  if (!found) throw new Error(`tab ${name} not found`)
  return found
}

/** Radix activates a tab on primary mousedown, so a bare `.click()` is not enough. */
async function activateTab(container: HTMLElement, name: string) {
  await act(async () => {
    tab(container, name).dispatchEvent(new MouseEvent('mousedown', { bubbles: true, button: 0 }))
  })
}

describe('anti-spam workspace tabs', () => {
  it('retains an unsaved rule description across tab navigation', async () => {
    api.authMe.mockResolvedValue({ ...me, can_manage_spam: true })
    api.spamRules.mockResolvedValue([
      {
        id: 'r1',
        name: 'EXAMPLE',
        kind: 'Header',
        description: 'Original',
        priority: 10,
        enable: true,
        condition: null,
      },
    ])
    const view = await mount('/spam?tab=rules')
    const open = async () =>
      act(async () =>
        view.container
          .querySelector<HTMLButtonElement>('button[aria-label="Details: EXAMPLE"]')!
          .click(),
      )
    try {
      await open()
      await act(async () => {
        const input = document.querySelector<HTMLInputElement>('#spam-rule-description')!
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
          input,
          'Unsaved description',
        )
        input.dispatchEvent(new Event('input', { bubbles: true }))
      })
      await act(async () => {
        await view.router.navigate({ to: '/spam', search: { tab: 'tags' } })
      })
      expect(document.querySelector('[role="dialog"]')).toBeNull()
      await act(async () => {
        await view.router.navigate({ to: '/spam', search: { tab: 'rules' } })
      })
      await open()
      expect(document.querySelector<HTMLInputElement>('#spam-rule-description')!.value).toBe(
        'Unsaved description',
      )
      expect(api.spamRules).toHaveBeenCalledTimes(1)
    } finally {
      await view.cleanup()
    }
  })
  it.each(['en', 'ru'])(
    'shows a short translated guide in every tab without extra queries (%s)',
    async (language) => {
      localStorage.setItem(LANGUAGE_STORAGE_KEY, language)
      const view = await mount('/spam?tab=rules')
      try {
        const overview = view.container.querySelector('details')!
        expect(overview.open).toBe(false)
        expect(overview.querySelector('summary')?.textContent).toContain(
          language === 'en' ? 'How anti-spam works' : 'Как работает антиспам',
        )
        await act(async () => overview.querySelector('summary')!.click())
        expect(overview.open).toBe(true)
        expect(overview.querySelectorAll('li')).toHaveLength(3)
        for (const id of [
          'settings',
          'rules',
          'tags',
          'dnsbl',
          'attachments',
          'learning',
          'services',
        ] as const) {
          await act(async () => {
            await view.router.navigate({ to: '/spam', search: { tab: id } })
          })
          const panel = view.container.querySelector<HTMLElement>(
            '[role="tabpanel"]:not([hidden])',
          )!
          expect(panel.querySelector('p')?.textContent?.length).toBeGreaterThan(60)
          expect(panel.textContent).not.toContain('spam.guide.')
        }
        expect(api.spamSettings).toHaveBeenCalledTimes(1)
        expect(api.spamRules).toHaveBeenCalledTimes(1)
        expect(api.spamTags).toHaveBeenCalledTimes(1)
        expect(api.spamDnsbl).toHaveBeenCalledTimes(1)
        expect(api.spamFileExtensions).toHaveBeenCalledTimes(1)
        expect(api.spamClassifier).toHaveBeenCalledTimes(1)
        expect(api.spamPyzor).toHaveBeenCalledTimes(1)
        expect(api.spamLlm).toHaveBeenCalledTimes(1)
      } finally {
        await view.cleanup()
      }
    },
  )
  it('issues only the active tab query and follows a tab change', async () => {
    const view = await mount('/spam?tab=rules')
    try {
      await vi.waitFor(() => expect(api.spamRules).toHaveBeenCalledTimes(1))
      expect(api.spamSettings).not.toHaveBeenCalled()
      expect(api.spamTags).not.toHaveBeenCalled()
      expect(api.spamDnsbl).not.toHaveBeenCalled()
      expect(api.spamFileExtensions).not.toHaveBeenCalled()
      expect(api.spamClassifier).not.toHaveBeenCalled()
      expect(api.spamPyzor).not.toHaveBeenCalled()
      expect(api.spamLlm).not.toHaveBeenCalled()

      await activateTab(view.container, 'Tags')
      await vi.waitFor(() => expect(api.spamTags).toHaveBeenCalledTimes(1))
    } finally {
      await view.cleanup()
    }
  })

  it('falls back to the settings tab for a wrong URL value', async () => {
    const view = await mount('/spam?tab=bogus')
    try {
      await vi.waitFor(() => expect(api.spamSettings).toHaveBeenCalledTimes(1))
      expect(api.spamRules).not.toHaveBeenCalled()
    } finally {
      await view.cleanup()
    }
  })

  it('keeps the settings draft mounted after switching away', async () => {
    const view = await mount('/spam?tab=settings')
    try {
      await vi.waitFor(() => expect(api.spamSettings).toHaveBeenCalledTimes(1))
      expect(view.container.querySelector('#spam-greylist')).not.toBeNull()

      await activateTab(view.container, 'Rules')
      await vi.waitFor(() => expect(api.spamRules).toHaveBeenCalledTimes(1))
      // The form stays mounted (hidden), so an unsaved draft is not discarded.
      expect(view.container.querySelector('#spam-greylist')).not.toBeNull()
      expect(
        view.container.querySelector('#spam-greylist')?.closest<HTMLElement>('[role="tabpanel"]')
          ?.hidden,
      ).toBe(true)
      expect(api.spamSettings).toHaveBeenCalledTimes(1)
    } finally {
      await view.cleanup()
    }
  })

  it('keeps a settings form visited through URL navigation, not just a tab click', async () => {
    const view = await mount('/spam?tab=rules')
    try {
      await act(async () => {
        await view.router.navigate({ to: '/spam', search: { tab: 'settings' } })
      })
      await vi.waitFor(() => expect(api.spamSettings).toHaveBeenCalledTimes(1))
      const field = view.container.querySelector('#spam-greylist')
      expect(field).not.toBeNull()
      await act(async () => {
        await view.router.navigate({ to: '/spam', search: { tab: 'tags' } })
      })
      expect(view.container.querySelector('#spam-greylist')).toBe(field)
      expect(field?.closest<HTMLElement>('[role="tabpanel"]')?.hidden).toBe(true)
    } finally {
      await view.cleanup()
    }
  })

  it('moves between tabs with the arrow keys', async () => {
    const view = await mount('/spam?tab=rules')
    try {
      expect(view.container.querySelector('[role="tablist"]')).not.toBeNull()
      const active = tab(view.container, 'Rules')
      expect(active.getAttribute('aria-selected')).toBe('true')
      active.focus()
      await act(async () => {
        active.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
      })
      await vi.waitFor(() =>
        expect(tab(view.container, 'Tags').getAttribute('aria-selected')).toBe('true'),
      )
      expect(api.spamTags).toHaveBeenCalledTimes(1)
    } finally {
      await view.cleanup()
    }
  })
})
