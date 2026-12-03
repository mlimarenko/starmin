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

import type { Me, Role, Users } from '@/api/endpoints'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const api = vi.hoisted(() => ({
  authMe: vi.fn(),
  users: vi.fn(),
  updateUser: vi.fn(),
  accounts: vi.fn(),
}))
vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  authMe: () => api.authMe(),
  users: () => api.users(),
  updateUser: (...args: unknown[]) => api.updateUser(...args),
  accounts: () => api.accounts(),
}))

const me: Me = {
  user_id: 1,
  login: 'admin',
  name: 'Admin',
  role: 'admin',
  csrf_token: 'csrf',
  can_manage: true,
  can_manage_branding: true,
  can_manage_users: true,
  can_view_server: true,
  can_manage_server: true,
  can_run_server_actions: true,
  can_run_diagnostics: true,
  can_manage_queue: true,
  can_manage_rules: true,
  can_manage_spam: true,
  can_read_mail: true,
  can_manage_mail: true,
  can_view_audit: true,
  can_view_metrics: true,
  can_view_queue: true,
  can_view_rules: true,
  can_view_spam: true,
}
const data: Users = {
  roles: [
    {
      role: 'observer',
      capabilities: ['view-directory', 'view-metrics', 'view-queue', 'view-rules', 'view-spam'],
    },
    { role: 'operator', capabilities: ['view-directory', 'manage-directory'] },
    { role: 'mail-support', capabilities: ['read-mail'] },
    { role: 'server-admin', capabilities: ['manage-spam'] },
    { role: 'admin', capabilities: ['manage-users', 'view-audit'] },
  ],
  items: [
    {
      id: 1,
      issuer: 'https://idp.example.com/',
      subject: 'admin',
      login: 'admin',
      name: 'Admin',
      role: 'admin',
      disabled: false,
      recovery: false,
    },
    {
      id: 2,
      issuer: 'urn:starmin:local',
      subject: 'recovery',
      login: 'recovery',
      name: 'Recovery',
      role: 'admin',
      disabled: false,
      recovery: true,
    },
    {
      id: 3,
      issuer: 'https://idp.example.com/',
      subject: 'alice',
      login: 'alice',
      name: 'Alice',
      role: 'observer',
      disabled: false,
      recovery: false,
    },
    {
      id: 4,
      issuer: 'https://idp.example.com/',
      subject: 'bob',
      login: 'bob',
      name: 'Bob',
      role: 'operator',
      disabled: true,
      recovery: false,
    },
  ],
}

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
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  api.authMe.mockReset().mockResolvedValue(me)
  api.users.mockReset().mockResolvedValue(data)
  api.updateUser.mockReset().mockResolvedValue({ ...data.items[2], disabled: true })
  api.accounts.mockReset().mockResolvedValue({ items: [], total: 0, page: 0, per_page: 25 })
})

afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.unstubAllGlobals()
})

async function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const router = createRouter({
    routeTree,
    history: createMemoryHistory({ initialEntries: ['/access'] }),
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

function button(label: string) {
  const found = [...document.querySelectorAll<HTMLButtonElement>('button')].find(
    (item) => item.textContent?.trim() === label || item.getAttribute('aria-label') === label,
  )
  if (!found) throw new Error(`button ${label} not found`)
  return found
}

describe('operator access', () => {
  it.each<Role>(['observer', 'operator', 'mail-support', 'server-admin'])(
    'does not query users for %s',
    async (role) => {
      api.authMe.mockResolvedValue({ ...me, role, can_manage_users: false })
      const view = await mount()
      try {
        expect(view.router.state.location.pathname).toBe('/mailboxes')
        expect(api.users).not.toHaveBeenCalled()
      } finally {
        await view.cleanup()
      }
    },
  )

  it.each(['en', 'ru'])(
    'renders translated access and protected identities (%s)',
    async (language) => {
      localStorage.setItem(LANGUAGE_STORAGE_KEY, language)
      const view = await mount()
      try {
        expect(view.container.querySelector('h1')?.textContent).toBe(
          language === 'en' ? 'Portal users' : 'Пользователи портала',
        )
        expect(view.container.querySelectorAll('tbody tr')).toHaveLength(4)
        expect(view.container.querySelectorAll('tbody button')).toHaveLength(2)
        expect(view.container.textContent).not.toMatch(/\baccess\.[a-z]/)
        expect(view.container.textContent).not.toContain('user.roles.')
      } finally {
        await view.cleanup()
      }
    },
  )

  it('uses shared search and sort controls without making actions a data column', async () => {
    const view = await mount()
    vi.useFakeTimers()
    try {
      await act(async () => button('Display name').click())
      expect(
        [...view.container.querySelectorAll('tbody tr')].map(
          (row) => row.firstElementChild?.textContent,
        ),
      ).toEqual(['admin', 'alice', 'bob', 'recovery'])
      const search = view.container.querySelector<HTMLInputElement>('input[type="search"]')!
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
          search,
          'alice',
        )
        search.dispatchEvent(new Event('input', { bubbles: true }))
      })
      await act(async () => {
        await vi.advanceTimersByTimeAsync(300)
      })
      expect(view.container.querySelectorAll('tbody tr')).toHaveLength(1)
      expect(view.container.querySelector('tbody')?.textContent).toContain('Alice')
      expect(view.container.querySelectorAll('[aria-label="Filter: Actions"]')).toHaveLength(0)
    } finally {
      vi.useRealTimers()
      await view.cleanup()
    }
  })

  it('confirms a disabled grant and sends the server-generated DTO', async () => {
    const view = await mount()
    try {
      await act(async () => button('Edit access for alice').click())
      expect(document.querySelector('[role="dialog"]')?.textContent).toContain(
        'existing sessions immediately',
      )
      expect(
        document.querySelector('[aria-labelledby="role-permissions-title"]')?.textContent,
      ).toContain('View mailboxes and lists')
      expect(view.container.querySelector('tbody')?.textContent).toContain('SSO')
      expect(view.container.querySelector('tbody')?.textContent).toContain('Local recovery')
      await act(async () =>
        document.querySelector<HTMLButtonElement>('#operator-disabled')!.click(),
      )
      await act(async () => button('Save').click())
      expect(api.updateUser).toHaveBeenCalledWith(3, { role: 'observer', disabled: true })
      expect(api.users.mock.calls.length).toBeGreaterThan(1)
    } finally {
      await view.cleanup()
    }
  })

  it('filters users by the translated role value list', async () => {
    const view = await mount()
    try {
      await act(async () => button('Filter: Role').click())
      const option = [...document.querySelectorAll<HTMLButtonElement>('[role="checkbox"]')].find(
        (item) => item.closest('label')?.textContent?.startsWith('Observer'),
      )
      expect(option).toBeDefined()
      await act(async () => option!.click())
      expect(view.container.querySelectorAll('tbody tr')).toHaveLength(1)
      expect(view.container.querySelector('tbody')?.textContent).toContain('Alice')
    } finally {
      await view.cleanup()
    }
  })

  it('assigns a role to an SSO identity and previews server-provided permissions', async () => {
    const scrollIntoView = Element.prototype.scrollIntoView
    Element.prototype.scrollIntoView = () => undefined
    const view = await mount()
    try {
      await act(async () => button('Edit access for alice').click())
      const trigger = document.querySelector<HTMLButtonElement>('#operator-role')!
      await act(async () =>
        trigger.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'ArrowDown' })),
      )
      const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(
        (element) => element.textContent?.trim() === 'Operator',
      )
      expect(option).toBeDefined()
      await act(async () => {
        option!.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Enter' }))
      })
      expect(
        document.querySelector('[aria-labelledby="role-permissions-title"]')?.textContent,
      ).toContain('Manage mailboxes, passwords and lists')
      expect(
        document.querySelector('[aria-labelledby="role-permissions-title"]')?.textContent,
      ).not.toContain('Read other people')
      await act(async () => button('Save').click())
      expect(api.updateUser).toHaveBeenCalledWith(3, { role: 'operator', disabled: false })
    } finally {
      await view.cleanup()
      Element.prototype.scrollIntoView = scrollIntoView
    }
  })

  it('keeps the edit open and translates a rejected safeguard', async () => {
    api.updateUser.mockRejectedValue({ code: 'users.last_admin' })
    const view = await mount()
    try {
      await act(async () => button('Edit access for alice').click())
      await act(async () =>
        document.querySelector<HTMLButtonElement>('#operator-disabled')!.click(),
      )
      await act(async () => button('Save').click())
      expect(document.querySelector('[role="dialog"] [role="alert"]')?.textContent).toBe(
        'At least one enabled administrator must remain.',
      )
    } finally {
      await view.cleanup()
    }
  })
})
