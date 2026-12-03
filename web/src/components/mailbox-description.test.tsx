// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'

import type { AccountDetail } from '@/api/endpoints'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'

import { MailboxOverview } from './mailbox-overview'

const { updateAccount } = vi.hoisted(() => ({ updateAccount: vi.fn() }))

vi.mock('@tanstack/react-router', () => ({
  Link: ({ children }: { children?: React.ReactNode }) => <a>{children}</a>,
}))
vi.mock('sonner', () => ({ toast: { success: vi.fn() } }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  updateAccount: (id: string, body: unknown) => updateAccount(id, body),
}))

const longName = 'Пример очень длинного имени 🚀 с юникодом и пробелами'

const account: AccountDetail = {
  id: 'a',
  email: 'alice@example.com',
  domain: 'example.com',
  kind: 'User',
  locked: false,
  aliases: [],
  description: longName,
  used_bytes: 0,
  quota_bytes: null,
  created_at: '2024-05-01T10:00:00Z',
  has_password: true,
  app_credentials: 0,
  lists: [],
}

beforeEach(() => {
  updateAccount.mockReset()
  updateAccount.mockResolvedValue({} as AccountDetail)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
})

afterEach(() => {
  document.body.innerHTML = ''
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('Mailbox description field', () => {
  it('labels the native description, renders long unicode and clears it explicitly', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } })
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    try {
      await act(async () => {
        root.render(
          <QueryClientProvider client={client}>
            <I18nProvider>
              <MailboxOverview account={account} canManage />
            </I18nProvider>
          </QueryClientProvider>,
        )
      })

      expect(container.textContent).toContain('Description')
      expect(container.textContent).not.toContain('Owner name')
      const textarea = container.querySelector('textarea')
      expect(textarea?.value).toBe(longName)
      expect(textarea?.getAttribute('aria-labelledby')).toBe('mailbox-description-label')
      expect(textarea?.getAttribute('aria-describedby')).toBe('mailbox-description-hint')
      expect(container.querySelector('#mailbox-description-hint')?.textContent).toContain(
        'store address',
      )

      const clear = [...container.querySelectorAll('button')].find(
        (element) => element.textContent?.trim() === 'Clear',
      )
      expect(clear).toBeDefined()
      await act(async () => clear?.click())
      await act(async () => {})
      expect(updateAccount).toHaveBeenCalledWith('a', { description: '' })
      expect(container.querySelector('textarea')?.value).toBe('')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })
})
