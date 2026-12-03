// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  QueryClient,
  QueryClientProvider,
  notifyManager,
  defaultScheduler,
} from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createMemoryHistory, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'

import { LANGUAGE_STORAGE_KEY, translate } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const apiTokens = vi.hoisted(() => vi.fn())
const createApiToken = vi.hoisted(() => vi.fn())
vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  apiTokens: () => apiTokens(),
  createApiToken: (...args: unknown[]) => createApiToken(...args),
  authMe: async () => ({
    user_id: 1,
    login: 'observer',
    name: 'Observer',
    role: 'observer',
    can_manage_users: false,
  }),
}))

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  createApiToken.mockReset()
  apiTokens.mockReset().mockResolvedValue({
    items: [],
    capabilities: [{ id: 'view-directory', available: true }],
    api_url: 'https://example.com/api/v1',
    openapi_url: 'https://example.com/api/v1/openapi.json',
    swagger_url: 'https://example.com/api/v1/docs/',
    mcp_url: 'https://example.com/api/v1/mcp',
  })
})

afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.unstubAllGlobals()
})

it.each(['en', 'ru'])(
  'presents API tokens and self-hosted docs beside the MCP example (%s)',
  async (language) => {
    localStorage.setItem(LANGUAGE_STORAGE_KEY, language)
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    const router = createRouter({
      routeTree,
      history: createMemoryHistory({ initialEntries: ['/tokens'] }),
      context: { queryClient: client },
    })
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
      expect(container.querySelector('h1')?.textContent).toBe(
        language === 'en' ? 'API tokens' : 'API-токены',
      )
      expect([...container.querySelectorAll('h2')].map((element) => element.textContent)).toEqual([
        'REST API',
        language === 'en' ? 'MCP connection' : 'Подключение MCP',
      ])
      const docs = container.querySelector<HTMLAnchorElement>(
        'a[href="https://example.com/api/v1/docs/"]',
      )!
      expect(docs.textContent).toContain('Swagger')
      expect(docs.rel).toBe('noopener noreferrer')
      expect(
        container.querySelector('a[href="https://example.com/api/v1/openapi.json"]'),
      ).not.toBeNull()
      const examples = [...container.querySelectorAll('pre')].map((element) => element.textContent)
      expect(examples[0]).toContain('Authorization: Bearer ${STARMIN_TOKEN}')
      expect(examples[0]).toContain('/accounts?per_page=25')
      expect(examples[1]).toContain('mcpServers')
      expect(container.textContent).not.toMatch(/\btokens\.[a-z]/)
      expect(container.querySelectorAll('section')[0].parentElement).toBe(
        container.querySelectorAll('section')[1].parentElement,
      )
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  },
)

/** Set an input value through its native setter so React observes the change. */
function setInputValue(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set
  setter?.call(input, value)
  input.dispatchEvent(new Event('input', { bubbles: true }))
}

/** A button whose visible text equals `label`. */
function buttonByText(root: ParentNode, label: string): HTMLButtonElement | undefined {
  return [...root.querySelectorAll('button')].find(
    (element) => element.textContent?.trim() === label,
  ) as HTMLButtonElement | undefined
}

describe('One-time token secret', () => {
  it('keeps the secret until the operator deliberately acknowledges it', async () => {
    localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
    createApiToken.mockResolvedValue({
      item: {
        id: 7,
        name: 'automation',
        capabilities: ['view-directory'],
        created_at: '2024-05-01T10:00:00Z',
        expires_at: '2024-06-01T10:00:00Z',
      },
      secret: 'starmin-onetime-secret',
    })
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    const router = createRouter({
      routeTree,
      history: createMemoryHistory({ initialEntries: ['/tokens'] }),
      context: { queryClient: client },
    })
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

      await act(async () => buttonByText(container, 'Create token')?.click())
      await act(async () =>
        setInputValue(document.querySelector<HTMLInputElement>('#token-name')!, 'automation'),
      )
      await act(async () =>
        document.querySelector<HTMLInputElement>('#token-scope-view-directory')!.click(),
      )
      await act(async () =>
        document.querySelector<HTMLButtonElement>('form button[type="submit"]')!.click(),
      )
      await act(async () => {})

      const secret = document.querySelector<HTMLInputElement>('#new-token-secret')
      expect(secret?.value).toBe('starmin-onetime-secret')
      // The one-time secret cannot be dismissed with an icon, Escape or an outside click.
      expect(document.querySelector('[data-slot="dialog-close"]')).toBeNull()

      const acknowledgeLabel = translate('en', 'tokens.secretSaved')
      const acknowledge = buttonByText(document.querySelector('[role="dialog"]')!, acknowledgeLabel)
      expect(acknowledge).not.toBeUndefined()
      expect(document.activeElement).toBe(acknowledge)

      await act(async () => {
        document.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
        )
      })
      expect(document.querySelector('#new-token-secret')).not.toBeNull()

      await act(async () => {
        document.body.dispatchEvent(
          new MouseEvent('pointerdown', { bubbles: true, cancelable: true, button: 0 }),
        )
      })
      expect(document.querySelector('#new-token-secret')).not.toBeNull()

      await act(async () => acknowledge!.click())
      expect(document.querySelector('#new-token-secret')).toBeNull()
      expect(document.body.textContent).not.toContain('starmin-onetime-secret')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })
})
