// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { createMemoryHistory, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'

import type { ListDetail } from '@/api/endpoints'
import { queryKeys } from '@/api/queries'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))

const { updateList } = vi.hoisted(() => ({ updateList: vi.fn() }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  authMe: () =>
    Promise.resolve({
      csrf_token: 'token',
      can_manage: true,
      can_read_mail: false,
      can_manage_mail: false,
      can_view_audit: false,
      can_view_metrics: true,
    }),
  updateList: (id: string, body: unknown) => updateList(id, body),
}))

const detail: ListDetail = {
  id: 'a',
  email: 'team@example.com',
  domain: 'example.com',
  description: 'Team list',
  member_count: 2,
  aliases: [],
  members: [
    { address: 'alice@example.com', kind: 'mailbox' },
    { address: 'bob@example.org', kind: 'external' },
  ],
}

beforeEach(() => {
  updateList.mockReset()
  updateList.mockResolvedValue(detail)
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

function change(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set
  setter?.call(input, value)
  input.dispatchEvent(new Event('input', { bubbles: true }))
}

/** Set the value through the native setter for the element's class, so React sees the change. */
function setControlValue(element: HTMLInputElement | HTMLTextAreaElement, value: string) {
  const proto =
    element instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : HTMLInputElement.prototype
  const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set
  setter?.call(element, value)
  element.dispatchEvent(new Event('input', { bubbles: true }))
}

/** A button whose visible text equals `label`. */
function buttonByText(root: ParentNode, label: string): HTMLButtonElement | undefined {
  return [...root.querySelectorAll('button')].find(
    (element) => element.textContent?.trim() === label,
  ) as HTMLButtonElement | undefined
}

describe('Mailing list membership editor', () => {
  it('co-locates the member search and the add action with the member list', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } })

    client.setQueryData(queryKeys.list('a'), detail)

    const router = createRouter({
      routeTree,
      history: createMemoryHistory({ initialEntries: ['/lists/a'] }),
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

      const memberList = [...container.querySelectorAll('ul')].find((list) =>
        list.textContent?.includes('bob@example.org'),
      )
      expect(memberList).toBeDefined()
      const section = memberList?.closest('section')
      expect(section).not.toBeNull()

      const search = section?.querySelector<HTMLInputElement>('#member-search')
      const add = section?.querySelector<HTMLInputElement>('#add-members')
      expect(search).not.toBeNull()
      expect(add).not.toBeNull()

      // The search filters the member list in place.
      await act(async () => {
        if (search) change(search, 'alice')
      })
      expect(memberList?.textContent).toContain('alice@example.com')
      expect(memberList?.textContent).not.toContain('bob@example.org')

      await act(async () => {
        if (search) change(search, '')
      })
      expect(memberList?.textContent).toContain('bob@example.org')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('adds every newline-separated address pasted into the multi-line field', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } })

    client.setQueryData(queryKeys.list('a'), detail)

    const router = createRouter({
      routeTree,
      history: createMemoryHistory({ initialEntries: ['/lists/a'] }),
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

      const add = container.querySelector<HTMLTextAreaElement>('#add-members')
      expect(add).not.toBeNull()
      // A single-line input silently concatenates a pasted multi-line list.
      expect(add?.tagName).toBe('TEXTAREA')
      const form = container.querySelector<HTMLFormElement>('#member-add-form')!
      const toggle = container.querySelector<HTMLButtonElement>(
        '[aria-controls="member-add-form"]',
      )!
      expect(form.hidden).toBe(true)
      expect(toggle.getAttribute('aria-expanded')).toBe('false')
      await act(async () => toggle.click())
      expect(form.hidden).toBe(false)
      expect(toggle.getAttribute('aria-expanded')).toBe('true')

      await act(async () => {
        if (add) setControlValue(add, 'carol@example.com\ndave@example.org')
      })
      await act(async () => toggle.click())
      expect(form.hidden).toBe(true)
      await act(async () => toggle.click())
      expect(add?.value).toBe('carol@example.com\ndave@example.org')

      const addButton = buttonByText(container, 'Add members')
      expect(addButton).toBeDefined()
      await act(async () => addButton?.click())
      await act(async () => {})

      expect(updateList).toHaveBeenCalledTimes(1)
      expect(updateList).toHaveBeenCalledWith('a', {
        add_members: ['carol@example.com', 'dave@example.org'],
      })
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })
})
