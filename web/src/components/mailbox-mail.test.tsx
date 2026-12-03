// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterContextProvider,
} from '@tanstack/react-router'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { I18nProvider as LocaleProvider } from '@/i18n/provider'

import { MailboxMail } from './mailbox-mail'

function I18nProvider({ children }: { children: React.ReactNode }) {
  const router = createRouter({ routeTree: createRootRoute(), history: createMemoryHistory() })
  return (
    <RouterContextProvider router={router}>
      <LocaleProvider>{children}</LocaleProvider>
    </RouterContextProvider>
  )
}

const hooks = vi.hoisted(() => ({
  messages: vi.fn(),
  message: vi.fn(),
  multiple: false,
  placeholder: false,
  failMessage: false,
  refreshFolders: vi.fn(),
  refreshMessages: vi.fn(),
  refreshMessage: vi.fn(),
}))

vi.mock('@/api/queries', () => ({
  useFolders: (id: string) => ({
    data: [
      { id: `${id}-inbox`, name: 'Inbox', role: 'inbox', unread: 0 },
      { id: `${id}-archive`, name: 'Archive', role: null, unread: 0 },
    ],
    isLoading: false,
    isError: false,
    refetch: hooks.refreshFolders,
  }),
  useMessages: (id: string, filters: unknown, enabled: boolean) => {
    hooks.messages(id, filters, enabled)
    return {
      isLoading: false,
      isError: false,
      isPlaceholderData: hooks.placeholder,
      refetch: hooks.refreshMessages,
      data: {
        total: 52,
        items: [
          {
            id: `${id}-message`,
            subject: `${id} subject`,
            from: [{ email: 'sender@example.com' }],
            received_at: '2026-09-30T12:00:00Z',
            seen: true,
            has_attachment: false,
            preview: 'First message excerpt',
          },
          ...(hooks.multiple
            ? [
                {
                  id: `${id}-second`,
                  subject: `${id} second`,
                  from: [{ email: 'second@example.com' }],
                  received_at: '2026-09-29T12:00:00Z',
                  seen: false,
                  has_attachment: true,
                  preview: 'Second message excerpt',
                },
              ]
            : []),
        ],
      },
    }
  },
  useMessage: (id: string, messageId: string | null) => {
    hooks.message(id, messageId)
    return {
      isLoading: false,
      isError: hooks.failMessage,
      error: hooks.failMessage
        ? { code: 'error.upstream', message: 'private upstream detail' }
        : null,
      refetch: hooks.refreshMessage,
      data: messageId
        ? {
            id: messageId,
            subject: `${id} opened`,
            from: [],
            to: [],
            cc: [],
            received_at: '2026-09-30T12:00:00Z',
            size: 4,
            attachments: [],
            text_body: `${id} body`,
          }
        : null,
    }
  },
}))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  hooks.messages.mockClear()
  hooks.message.mockClear()
  hooks.multiple = false
  hooks.placeholder = false
  hooks.failMessage = false
  hooks.refreshFolders.mockClear()
  hooks.refreshMessages.mockClear()
  hooks.refreshMessage.mockClear()
  localStorage.setItem('starmin.lang', 'en')
})

afterEach(() => {
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

describe('MailboxMail', () => {
  it('navigates only the current page, returns focus to the list, and does not prefetch bodies', async () => {
    hooks.multiple = true
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    const button = (name: string) => {
      const result = [...container.querySelectorAll('button')].find(
        (item) => item.getAttribute('aria-label') === name || item.textContent?.includes(name),
      )
      expect(result).toBeDefined()
      return result!
    }
    try {
      await act(async () =>
        root.render(
          <I18nProvider>
            <MailboxMail accountId="a" email="a@example.com" canManageMail={false} />
          </I18nProvider>,
        ),
      )
      expect(hooks.message).toHaveBeenLastCalledWith('a', null)
      expect(container.textContent).toContain('First message excerpt')
      const opened = button('a subject')
      expect(opened.classList.contains('border-l-transparent')).toBe(true)
      await act(async () => opened.click())
      expect(opened.classList.contains('border-l-primary')).toBe(true)
      expect(opened.classList.contains('border-l-transparent')).toBe(false)
      expect(opened.querySelector('p')?.classList.contains('text-foreground/80')).toBe(true)
      expect(opened.querySelector('.text-muted-foreground')).toBeNull()
      expect(document.activeElement?.getAttribute('aria-label')).toBe('Message reader')
      expect(container.querySelector('[aria-label="Messages"]')?.className).toContain(
        'hidden lg:flex',
      )
      expect(container.textContent).toContain('1 of 2 on this page')
      expect(button('Previous message on this page').disabled).toBe(true)
      await act(async () => button('Next message on this page').click())
      expect(hooks.message).toHaveBeenLastCalledWith('a', 'a-second')
      expect(container.textContent).toContain('2 of 2 on this page')
      expect(button('Next message on this page').disabled).toBe(true)
      await act(async () => button('Previous message on this page').click())
      expect(hooks.message).toHaveBeenLastCalledWith('a', 'a-message')
      await act(async () => button('Back to messages').click())
      expect(hooks.message).toHaveBeenLastCalledWith('a', null)
      expect(document.activeElement).toBe(opened)
      expect(opened.classList.contains('border-l-transparent')).toBe(true)
      expect(opened.classList.contains('border-l-primary')).toBe(false)
      expect(hooks.messages).toHaveBeenLastCalledWith(
        'a',
        { folder: 'a-inbox', q: undefined, page: 0, per_page: 25 },
        true,
      )
      expect(container.querySelector('[aria-label="Messages"]')?.className).not.toContain('hidden')
      expect(container.querySelector('[role="checkbox"]')).toBeNull()
      await act(async () => button('Refresh').click())
      expect(hooks.refreshFolders).toHaveBeenCalledTimes(1)
      expect(hooks.refreshMessages).toHaveBeenCalledTimes(1)
      expect(hooks.refreshMessage).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('clears an opened message when the search changes without taking focus from the search field', async () => {
    vi.useFakeTimers()
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    try {
      await act(async () =>
        root.render(
          <I18nProvider>
            <MailboxMail accountId="a" email="a@example.com" canManageMail={false} />
          </I18nProvider>,
        ),
      )
      await act(async () =>
        [...container.querySelectorAll('button')]
          .find((item) => item.textContent?.includes('a subject'))!
          .click(),
      )
      const search = container.querySelector('input[type="search"]') as HTMLInputElement
      await act(async () => {
        search.focus()
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
          search,
          'invoice',
        )
        search.dispatchEvent(new Event('input', { bubbles: true }))
        search.dispatchEvent(new Event('change', { bubbles: true }))
      })
      await act(async () => vi.advanceTimersByTime(300))
      expect(hooks.message).toHaveBeenLastCalledWith('a', null)
      expect(hooks.messages).toHaveBeenLastCalledWith(
        'a',
        { folder: 'a-inbox', q: 'invoice', page: 0, per_page: 25 },
        true,
      )
      expect(container.textContent).not.toContain('a body')
      expect(document.activeElement).toBe(search)
    } finally {
      await act(async () => root.unmount())
      vi.useRealTimers()
    }
  })

  it('blocks opening placeholder rows and lets the reader leave a failed message', async () => {
    hooks.placeholder = true
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    const render = async () =>
      act(async () =>
        root.render(
          <I18nProvider>
            <MailboxMail accountId="a" email="a@example.com" canManageMail={false} />
          </I18nProvider>,
        ),
      )
    try {
      await render()
      let row = [...container.querySelectorAll('button')].find((item) =>
        item.textContent?.includes('a subject'),
      )!
      expect(row.disabled).toBe(true)
      await act(async () => row.click())
      expect(hooks.message).toHaveBeenLastCalledWith('a', null)
      hooks.placeholder = false
      hooks.failMessage = true
      await render()
      row = [...container.querySelectorAll('button')].find((item) =>
        item.textContent?.includes('a subject'),
      )!
      await act(async () => row.click())
      expect(container.textContent).not.toContain('private upstream detail')
      const back = [...container.querySelectorAll('button')].find(
        (item) => item.textContent === 'Back to messages',
      )!
      await act(async () => back.click())
      expect(hooks.message).toHaveBeenLastCalledWith('a', null)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('does not carry folder, page or opened message into another mailbox', async () => {
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)

    const render = async (accountId: string, canManageMail = false) => {
      await act(async () => {
        root.render(
          <I18nProvider>
            <MailboxMail
              accountId={accountId}
              email={`${accountId}@example.com`}
              canManageMail={canManageMail}
            />
          </I18nProvider>,
        )
      })
    }

    const click = async (button: HTMLButtonElement | undefined) => {
      expect(button).toBeDefined()
      await act(async () => button?.click())
    }

    try {
      await render('a')
      expect(container.querySelector('[role="checkbox"]')).toBeNull()
      expect(container.textContent).not.toContain('Move to trash')
      await render('a', true)
      await click(container.querySelector('[role="checkbox"]') as HTMLButtonElement)
      expect(container.textContent).toContain('1 selected')
      await click(
        [...container.querySelectorAll('button')].find((button) =>
          button.textContent?.includes('Archive'),
        ),
      )
      await click(
        [...container.querySelectorAll('button')].find(
          (button) => button.getAttribute('aria-label') === 'Next',
        ),
      )
      await click(
        [...container.querySelectorAll('button')].find((button) =>
          button.textContent?.includes('a subject'),
        ),
      )
      expect(hooks.messages).toHaveBeenLastCalledWith(
        'a',
        { folder: 'a-archive', q: undefined, page: 1, per_page: 25 },
        true,
      )
      expect(hooks.message).toHaveBeenLastCalledWith('a', 'a-message')
      expect(container.textContent).toContain('0 selected')
      expect(container.textContent).toContain('a body')

      await click(
        [...container.querySelectorAll('button')].find(
          (button) => button.getAttribute('aria-label') === 'Next',
        ),
      )
      expect(hooks.message).toHaveBeenLastCalledWith('a', null)
      expect(container.textContent).not.toContain('a body')

      await render('b')
      expect(hooks.messages).toHaveBeenLastCalledWith(
        'b',
        { folder: 'b-inbox', q: undefined, page: 0, per_page: 25 },
        true,
      )
      expect(hooks.message).toHaveBeenLastCalledWith('b', null)
      expect(container.textContent).not.toContain('a body')
      expect(container.textContent).toContain('b subject')
    } finally {
      await act(async () => root.unmount())
    }
  })
})
