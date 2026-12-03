// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { createMemoryHistory, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'

import { queryKeys } from '@/api/queries'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const mail = vi.hoisted(() => ({ viewer: vi.fn(), folders: vi.fn(), messages: vi.fn() }))

vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('@/components/mailbox-overview', () => ({ MailboxOverview: () => null }))
vi.mock('@/components/mailbox-rules', () => ({ MailboxRules: () => null }))
vi.mock('@/components/mailbox-mail', () => ({ MailboxMail: mail.viewer }))
vi.mock('@/components/password-dialog', () => ({
  PasswordDialog: ({ email }: { email: string }) => <div role="dialog">Password for {email}</div>,
}))

vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  authMe: () =>
    Promise.resolve({
      csrf_token: 'token',
      can_manage: true,
      can_view_rules: true,
      can_manage_rules: true,
      can_read_mail: false,
      can_manage_mail: true,
      can_view_audit: false,
      can_view_metrics: true,
    }),
  account: (id: string) =>
    Promise.resolve({ id, email: `${id}@example.com`, aliases: [], lists: [] }),
  folders: (id: string) => {
    mail.folders(id)
    return Promise.resolve([{ id: 'inbox', name: 'Inbox', role: 'inbox' }])
  },
  messages: mail.messages,
}))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.spyOn(window, 'scrollTo').mockImplementation(() => {})
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  mail.viewer.mockClear()
  mail.folders.mockClear()
  mail.messages.mockClear()
})

afterEach(() => {
  document.body.innerHTML = ''
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('Detail navigation', () => {
  it.each([
    ['mailboxes', 'password'],
    ['mailboxes', 'delete'],
    ['mailboxes', 'cleanup'],
    ['lists', 'delete'],
  ] as const)(
    'resets the %s detail and open %s dialog before switching to a cached object',
    async (section, dialog) => {
      const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } })

      for (const id of ['a', 'b']) {
        client.setQueryData(queryKeys.account(id), {
          id,
          email: `${id}@example.com`,
          aliases: [],
          lists: [],
        })
        client.setQueryData(queryKeys.list(id), {
          id,
          email: `${id}@example.com`,
          description: `${id} description`,
          aliases: [],
          members: [],
        })
      }
      const router = createRouter({
        routeTree,
        history: createMemoryHistory({ initialEntries: [`/${section}/a`] }),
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
        expect(container.textContent).toContain('a@example.com')
        if (section === 'lists') {
          expect(container.querySelector('textarea')?.value).toBe('a description')
        }
        const label =
          dialog === 'cleanup'
            ? 'Clean up mail'
            : dialog === 'password'
              ? 'Set password'
              : section === 'lists'
                ? 'Delete list'
                : 'Delete mailbox'
        const button = [...container.querySelectorAll('button')].find(
          (element) => element.textContent?.trim() === label,
        )
        expect(button).toBeDefined()
        await act(async () => button?.click())
        expect(document.querySelector('[role="dialog"], [role="alertdialog"]')).not.toBeNull()
        if (dialog === 'cleanup') {
          expect(mail.folders).toHaveBeenCalledWith('a')
          expect(mail.viewer).not.toHaveBeenCalled()
          expect(mail.messages).not.toHaveBeenCalled()
          expect(document.body.textContent).toContain('a@example.com')
        }

        await act(async () => {
          await router.navigate({
            to: section === 'lists' ? '/lists/$id' : '/mailboxes/$id',
            params: { id: 'b' },
          })
        })
        expect(container.textContent).toContain('b@example.com')
        expect(document.querySelector('[role="dialog"], [role="alertdialog"]')).toBeNull()
        if (section === 'lists') {
          expect(container.querySelector('textarea')?.value).toBe('b description')
        }
      } finally {
        await act(async () => root.unmount())
        client.clear()
      }
    },
  )
})
