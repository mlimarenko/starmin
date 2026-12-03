// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterContextProvider,
} from '@tanstack/react-router'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MailPage } from './mail'
import type { MessageChange } from './mail-api'

const api = vi.hoisted(() => ({
  folders: vi.fn(),
  messages: vi.fn(),
  message: vi.fn(),
  change: vi.fn(),
  thread: vi.fn(),
  create: vi.fn(),
  rename: vi.fn(),
  remove: vi.fn(),
  forward: vi.fn(),
  identities: vi.fn(),
  preferences: {
    messages_per_page: 25,
    default_folder: null as string | null,
    density: 'comfortable',
  },
}))
vi.mock('./mail-api', () => ({
  listFolders: api.folders,
  listMessages: api.messages,
  getMessage: api.message,
  changeMessage: api.change,
  getThread: api.thread,
  listIdentities: api.identities,
  createFolder: api.create,
  renameFolder: api.rename,
  deleteFolder: api.remove,
  getDraft: vi.fn(),
  replyMessage: vi.fn(),
  forwardMessage: api.forward,
  saveDraft: vi.fn(),
  uploadAttachment: vi.fn(),
  sendMessage: vi.fn(),
  getOperation: vi.fn(),
  partUrl: (id: string, blob: string) => `/api/v1/mail/messages/${id}/parts/${blob}`,
  rawUrl: (id: string) => `/api/v1/mail/messages/${id}/raw`,
}))
vi.mock('@/i18n/provider', () => ({
  useI18n: () => ({ t: (key: string) => key, formatError: () => 'translated error' }),
}))
vi.mock('./preferences-api', () => ({ useUserPreferences: () => api.preferences }))

let root: Root
let container: HTMLDivElement
let client: QueryClient
const summary = {
  id: 'message',
  subject: 'Hello',
  from: [{ email: 'sender@example.org' }],
  to: [],
  received_at: '2026-01-02T03:04:05Z',
  seen: false,
  starred: false,
  thread_id: 'thread',
  mailbox_ids: ['inbox'],
  preview: 'Preview',
}
const detail = {
  ...summary,
  cc: [],
  reply_to: [],
  bcc: [],
  attachments: [{ blob_id: 'own-blob', name: 'file.txt', mime: 'text/plain', size: 4 }],
  text_body: 'Text',
  html_body: '<p>Safe body</p>',
  blob_id: 'raw',
}

async function settle() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1)
  })
}
async function renderPage() {
  const router = createRouter({ routeTree: createRootRoute(), history: createMemoryHistory() })
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <RouterContextProvider router={router}>
          <MailPage />
        </RouterContextProvider>
      </QueryClientProvider>,
    ),
  )
  await settle()
  await settle()
}

async function coldLoad() {
  await act(async () => root.render(null))
  client.clear()
  api.messages.mockClear()
  await renderPage()
}
async function click(text: string) {
  const button = [...document.querySelectorAll('button')].find(
    (button) => button.textContent?.includes(text) || button.getAttribute('aria-label') === text,
  )
  expect(button).toBeDefined()
  await act(async () => button!.click())
  await settle()
}
async function menuAction(menu: string, item: string) {
  const trigger = [...document.querySelectorAll('button')].find(
    (button) => button.textContent?.includes(menu) || button.getAttribute('aria-label') === menu,
  )!
  expect(trigger).toBeDefined()
  await act(async () =>
    trigger.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })),
  )
  await settle()
  const action = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find(
    (element) => element.textContent === item,
  )
  expect(action).toBeDefined()
  await act(async () => action!.click())
  await settle()
}
async function typeInput(selector: string, value: string) {
  const input = document.querySelector<HTMLInputElement>(selector)
  expect(input).not.toBeNull()
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value)
    input!.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await settle()
}
async function chooseOption(trigger: Element, label: string) {
  await act(async () =>
    trigger.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true })),
  )
  const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(
    (item) => item.textContent === label,
  )
  expect(option, `option ${label}`).toBeDefined()
  await act(async () => option!.click())
  await settle()
}
function buttons(scope: ParentNode, text: string) {
  return [...scope.querySelectorAll('button')].filter((button) =>
    button.textContent?.includes(text),
  )
}
function desktopFolders(scope: ParentNode, text: string) {
  return buttons(scope.querySelector('nav > ul')!, text)
}

beforeEach(async () => {
  api.preferences = { messages_per_page: 25, default_folder: null, density: 'comfortable' }
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // jsdom has no layout scrolling; Radix Select and Dialog still call the browser method.
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', {
    configurable: true,
    value: vi.fn(),
  })
  api.folders.mockResolvedValue([
    { id: 'inbox', name: 'Inbox', role: 'inbox', unread: 1 },
    { id: 'archive', name: 'Archive', role: 'archive', unread: 0 },
  ])
  api.messages.mockResolvedValue({ total: 100, items: [summary] })
  api.message.mockResolvedValue(detail)
  api.identities.mockResolvedValue([{ id: 'identity', email: 'me@example.org', name: 'Me' }])
  api.change.mockResolvedValue({ id: 'message' })
  api.thread.mockResolvedValue([detail])
  api.create.mockResolvedValue({ id: 'created' })
  api.rename.mockResolvedValue({ id: 'renamed' })
  api.remove.mockResolvedValue({ id: 'removed' })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: Infinity } } })
  await renderPage()
})

afterEach(async () => {
  await act(async () => root.unmount())
  client.clear()
  container.remove()
  vi.clearAllMocks()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('personal mail reader', () => {
  describe('pending message actions', () => {
    const closingActions = ['move', 'archive', 'junk', 'trash', 'delete'] as const

    async function prepareMessages() {
      const next = { ...summary, id: 'next-message', subject: 'Next message' }
      api.folders.mockResolvedValue([
        { id: 'inbox', name: 'Inbox', role: 'inbox', unread: 1 },
        { id: 'archive', name: 'Archive', role: 'archive', unread: 0 },
        { id: 'junk', name: 'Junk', role: 'junk', unread: 0 },
        { id: 'trash', name: 'Trash', role: 'trash', unread: 0 },
      ])
      api.messages.mockResolvedValue({ total: 2, items: [summary, next] })
      api.message.mockImplementation(async (id: string) =>
        id === next.id ? { ...detail, ...next } : detail,
      )
      await coldLoad()
      await click('Hello')
      let resolve!: (value: { id: string }) => void
      let reject!: (cause: Error) => void
      api.change.mockImplementationOnce(
        () =>
          new Promise<{ id: string }>((onResolve, onReject) => {
            resolve = onResolve
            reject = onReject
          }),
      )
      return { resolve: () => resolve({ id: summary.id }), reject: (cause: Error) => reject(cause) }
    }

    async function startAction(action: MessageChange['action']) {
      if (action === 'move' || action === 'copy') {
        await menuAction('personalMail.moreActions', `personalMail.${action}`)
        await chooseOption(
          document.querySelector('[aria-label="personalMail.destination"]')!,
          'personalMail.folders.archive',
        )
        await act(async () =>
          buttons(document.querySelector('[role="dialog"]')!, `personalMail.${action}`)[0].click(),
        )
        await settle()
      } else if (action === 'delete') {
        await menuAction('personalMail.moreActions', 'personalMail.deleteForever')
        await click('common.delete')
      } else if (action === 'junk') {
        await menuAction('personalMail.moreActions', 'personalMail.junk')
      } else {
        await click(
          action === 'seen'
            ? 'personalMail.markRead'
            : action === 'star'
              ? 'personalMail.star'
              : `personalMail.${action}`,
        )
      }
      expect(api.change).toHaveBeenCalledExactlyOnceWith(
        summary.id,
        action === 'move' || action === 'copy' ? { action, folder_id: 'archive' } : { action },
      )
    }

    function expectReader(id: string, subject: string) {
      const reader = container.querySelector('[aria-label="personalMail.reader"]')!
      expect(reader.querySelector('h2')?.textContent).toBe(subject)
      expect(reader.querySelector(`a[href="/api/v1/mail/messages/${id}/raw"]`)).not.toBeNull()
      const row = container.querySelector('[aria-label="personalMail.messageList"]')!
      expect(buttons(row, subject)[0].getAttribute('aria-current')).toBe('true')
    }

    it.each(closingActions)('%s completion preserves a newer selection', async (action) => {
      const pending = await prepareMessages()
      await startAction(action)
      await click('Next message')
      expectReader('next-message', 'Next message')
      // Mutation controls stay disabled, but message navigation must remain available.
      await click('personalMail.archive')
      expect(api.change).toHaveBeenCalledTimes(1)
      await act(async () => pending.resolve())
      await settle()
      expectReader('next-message', 'Next message')
      expect(api.change).toHaveBeenCalledTimes(1)
    })

    it.each(closingActions)('%s completion closes its still-selected target', async (action) => {
      const pending = await prepareMessages()
      await startAction(action)
      await act(async () => pending.resolve())
      await settle()
      expect(container.querySelector('[aria-label="personalMail.reader"]')?.textContent).toContain(
        'mail.selectMessage',
      )
      expect(container.querySelector('iframe')).toBeNull()
      expect(api.change).toHaveBeenCalledTimes(1)
    })

    it.each(closingActions)(
      '%s failure preserves a newer selection without retrying',
      async (action) => {
        const pending = await prepareMessages()
        await startAction(action)
        await click('Next message')
        await act(async () => pending.reject(new Error('offline')))
        await settle()
        expectReader('next-message', 'Next message')
        expect(container.querySelector('[role="alert"]')?.textContent).toBe('translated error')
        expect(api.change).toHaveBeenCalledTimes(1)
      },
    )

    it.each(['seen', 'star', 'copy'] as const)(
      '%s completion keeps the reader open',
      async (action) => {
        const pending = await prepareMessages()
        await startAction(action)
        await act(async () => pending.resolve())
        await settle()
        expectReader(summary.id, summary.subject)
        expect(api.change).toHaveBeenCalledTimes(1)
      },
    )
  })

  it('names icon actions, reflects favorite state, and hides rare actions behind the menu', async () => {
    api.message.mockResolvedValue({ ...detail, starred: true })
    await click('Hello')
    const star = container.querySelector<HTMLButtonElement>(
      'button[aria-label="personalMail.unstar"]',
    )!
    expect(star.getAttribute('aria-pressed')).toBe('true')
    expect(star.textContent).toBe('')
    expect(buttons(container, 'personalMail.deleteForever')).toHaveLength(0)
    expect(container.querySelector('[aria-label="personalMail.destination"]')).toBeNull()
    await act(async () => star.click())
    await settle()
    expect(api.change).toHaveBeenCalledExactlyOnceWith('message', { action: 'unstar' })
    expect(api.identities).toHaveBeenCalledTimes(1)
  })
  it('keeps a failed copy in its own dialog and permits an explicit retry', async () => {
    api.change.mockRejectedValueOnce(new Error('offline'))
    await click('Hello')
    await menuAction('personalMail.moreActions', 'personalMail.copy')
    await chooseOption(
      document.querySelector('[aria-label="personalMail.destination"]')!,
      'personalMail.folders.archive',
    )
    const dialog = () => document.querySelector('[role="dialog"]')!
    await act(async () => buttons(dialog(), 'personalMail.copy')[0].click())
    await settle()
    expect(dialog().querySelector('[role="alert"]')?.textContent).toBe('translated error')
    expect(api.change).toHaveBeenCalledTimes(1)
    expect(
      document.querySelector('[aria-label="personalMail.destination"]')?.textContent,
    ).toContain('personalMail.folders.archive')
    await act(async () => buttons(dialog(), 'personalMail.copy')[0].click())
    await settle()
    expect(api.change).toHaveBeenCalledTimes(2)
    expect(document.querySelector('[role="dialog"]')).toBeNull()
  })
  it('uses one border colour for the selected message marker', async () => {
    const row = buttons(
      container.querySelector('[aria-label="personalMail.messageList"]')!,
      'Hello',
    )[0]
    expect(row.classList.contains('border-l-transparent')).toBe(true)
    await act(async () => row.click())
    await settle()
    expect(row.getAttribute('aria-current')).toBe('true')
    expect(row.classList.contains('border-l-primary')).toBe(true)
    expect(row.classList.contains('border-l-transparent')).toBe(false)
    expect(row.querySelector('time')?.classList.contains('text-foreground/80')).toBe(true)
    expect(row.querySelector('.text-muted-foreground')).toBeNull()
  })

  it('does not assert an empty folder after a failed folder read and recovers through Retry', async () => {
    api.folders.mockRejectedValue(new Error('offline'))
    await coldLoad()
    expect(container.querySelector('[role="alert"]')).not.toBeNull()
    expect(container.textContent).not.toContain('mail.noMessages')
    expect(api.messages).not.toHaveBeenCalled()
    api.folders.mockResolvedValue([{ id: 'inbox', name: 'Inbox', role: 'inbox', unread: 0 }])
    api.messages.mockResolvedValue({ items: [], total: 0 })
    await click('common.retry')
    await settle()
    expect(api.messages).toHaveBeenCalled()
    expect(container.textContent).toContain('mail.noMessages')
  })
  it('does not assert an empty folder while folders are pending or no folder exists', async () => {
    let complete!: (folders: never[]) => void
    api.folders.mockImplementation(
      () =>
        new Promise((resolve) => {
          complete = resolve
        }),
    )
    await coldLoad()
    expect(container.textContent).not.toContain('mail.noMessages')
    expect(api.messages).not.toHaveBeenCalled()
    await act(async () => complete([]))
    await settle()
    expect(container.textContent).not.toContain('mail.noMessages')
    expect(api.messages).not.toHaveBeenCalled()
  })
  it('does not assert an empty folder after a failed message read', async () => {
    api.messages.mockRejectedValue(new Error('offline'))
    await coldLoad()
    expect(container.querySelector('[role="alert"]')).not.toBeNull()
    expect(container.textContent).not.toContain('mail.noMessages')
  })
  it('applies central page size, validated default folder and real density changes without overriding manual navigation', async () => {
    api.preferences.default_folder = 'archive'
    await renderPage()
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'archive',
      q: undefined,
      page: 0,
      per_page: 25,
    })
    await click('personalMail.folders.inbox')
    api.preferences.messages_per_page = 10
    api.preferences.density = 'compact'
    await renderPage()
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'inbox',
      q: undefined,
      page: 0,
      per_page: 10,
    })
    const row = () =>
      [...container.querySelectorAll('button')].find((button) =>
        button.textContent?.includes('Hello'),
      )!
    expect(row().className).toContain('py-1')
    const next = container.querySelector<HTMLButtonElement>('button[aria-label="common.next"]')!
    await act(async () => next.click())
    await settle()
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'inbox',
      q: undefined,
      page: 1,
      per_page: 10,
    })
    api.preferences.density = 'comfortable'
    await renderPage()
    expect(row().className).toContain('p-4')
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'inbox',
      q: undefined,
      page: 1,
      per_page: 10,
    })
    api.preferences.default_folder = 'foreign-folder'
    api.preferences.messages_per_page = 50
    await renderPage()
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'inbox',
      q: undefined,
      page: 0,
      per_page: 50,
    })
    expect(api.messages.mock.calls.every(([query]) => query.folder !== 'foreign-folder')).toBe(true)
  })
  it('owner reads never mutate flags or opt into remote images implicitly', async () => {
    await click('Hello')
    expect(api.message).toHaveBeenCalledWith('message', false)
    expect(api.change).not.toHaveBeenCalled()
    const frame = container.querySelector('iframe')!
    expect(frame.getAttribute('sandbox')).not.toContain('allow-scripts')
    expect(frame.srcdoc).toContain("default-src 'none'")
    expect(frame.srcdoc).not.toContain("img-src 'self' https:")
    expect(
      container.querySelector('a[href="/api/v1/mail/messages/message/parts/own-blob"]'),
    ).not.toBeNull()
    await click('personalMail.loadRemote')
    expect(api.message).toHaveBeenLastCalledWith('message', true)
    expect(api.change).not.toHaveBeenCalled()
    expect(
      client
        .getQueryCache()
        .getAll()
        .every((query) => query.queryKey[0] === 'mail-user'),
    ).toBe(true)
  })
  it('changes flags only with a real explicit control and resets the reader on folder change', async () => {
    await click('Hello')
    await click('personalMail.markRead')
    expect(api.change).toHaveBeenCalledWith('message', { action: 'seen' })
    await click('personalMail.folders.archive')
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'archive',
      q: undefined,
      page: 0,
      per_page: 25,
    })
    expect(container.querySelector('iframe')).toBeNull()
  })
  it('requires confirmation before irreversible deletion', async () => {
    await click('Hello')
    await menuAction('personalMail.moreActions', 'personalMail.deleteForever')
    expect(api.change).not.toHaveBeenCalled()
    const dialog = document.querySelector('[role="alertdialog"]')
    expect(dialog).not.toBeNull()
    const confirm = [...dialog!.querySelectorAll('button')].find(
      (button) => button.textContent === 'common.delete',
    )!
    await act(async () => confirm.click())
    await settle()
    expect(api.change).toHaveBeenCalledWith('message', { action: 'delete' })
  })
  it('forwards through the native API keeping the source HTML and attachments instead of concatenating plain text', async () => {
    api.forward.mockResolvedValue({
      identity_id: 'identity',
      subject: 'Fwd: Hello',
      text: 'Text',
      html: '<p>Safe body</p>',
      to: [],
      cc: [],
      bcc: [],
      attachments: [
        {
          blob_id: 'b-img',
          name: 'logo.png',
          mime: 'image/png',
          cid: 'pic@example.org',
          inline: true,
        },
        { blob_id: 'own-blob', name: 'file.txt', mime: 'text/plain', cid: null, inline: false },
      ],
      reply_to_message: null,
      forward_of_message: 'message',
    })
    await click('Hello')
    await click('personalMail.forward')
    expect(api.forward).toHaveBeenCalledWith('message')
    const subject = document.getElementById('compose-subject') as HTMLInputElement
    expect(subject?.value).toBe('Fwd: Hello')
    // Both the inline image and the regular file survive; the old path dropped both.
    const dialog = document.querySelector('[role="dialog"]')!
    expect(dialog.querySelector('.ProseMirror')?.textContent).toContain('Safe body')
    expect((document.getElementById('compose-bcc') as HTMLInputElement).value).toBe('')
    expect(dialog.textContent).toContain('logo.png')
    expect(dialog.textContent).toContain('file.txt')
  })
})

describe('personal mail folder hierarchy', () => {
  const hierarchy = [
    { id: 'inbox', name: 'Inbox', role: 'inbox', unread: 1 },
    { id: 'parent', name: 'Work', unread: 0 },
    { id: 'child', name: 'Project', parent_id: 'parent', unread: 3 },
  ]

  it('nests a native child under its parent and queries the child id when selected', async () => {
    api.folders.mockResolvedValue(hierarchy)
    await coldLoad()
    const nav = container.querySelector('nav')!
    const parentButton = buttons(nav, 'Work')[0]
    expect(parentButton).toBeDefined()
    const parentItem = parentButton.closest('li')!
    const toggle = parentItem.querySelector<HTMLButtonElement>(
      'button[aria-label="personalMail.collapseFolder"]',
    )!
    expect(toggle.getAttribute('aria-expanded')).toBe('true')
    const childButton = buttons(parentItem.querySelector('ul')!, 'Project')[0]
    expect(childButton).toBeDefined()
    await act(async () => childButton.click())
    await settle()
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'child',
      q: undefined,
      page: 0,
      per_page: 25,
    })
    expect(desktopFolders(container, 'Project')[0].getAttribute('aria-current')).toBe('page')
  })

  it('collapses and expands a labeled branch and reopens the chosen anchor', async () => {
    api.folders.mockResolvedValue(hierarchy)
    await coldLoad()
    const collapse = container.querySelector<HTMLButtonElement>(
      'button[aria-label="personalMail.collapseFolder"]',
    )!
    await act(async () => collapse.click())
    await settle()
    expect(desktopFolders(container, 'Project')).toHaveLength(0)
    expect(
      container
        .querySelector('button[aria-label="personalMail.expandFolder"]')!
        .getAttribute('aria-expanded'),
    ).toBe('false')
    // A default that names the hidden child reopens its ancestor branch.
    api.preferences.default_folder = 'child'
    await renderPage()
    await settle()
    expect(desktopFolders(container, 'Project')).toHaveLength(1)
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'child',
      q: undefined,
      page: 0,
      per_page: 25,
    })
  })

  it('keeps a newer folder choice when a pending deletion completes', async () => {
    api.folders.mockResolvedValue(hierarchy)
    await coldLoad()
    await act(async () => buttons(container.querySelector('nav')!, 'Work')[0].click())
    await settle()
    let resolve!: (value: { id: string }) => void
    api.remove.mockImplementationOnce(
      () =>
        new Promise<{ id: string }>((onResolve) => {
          resolve = onResolve
        }),
    )
    await menuAction('personalMail.folderActions', 'personalMail.deleteFolder')
    await click('common.delete')
    expect(api.remove).toHaveBeenCalledExactlyOnceWith('parent')
    // Folder navigation stays available while the deletion is in flight.
    await act(async () => desktopFolders(container, 'Project')[0].click())
    await settle()
    await act(async () => resolve({ id: 'parent' }))
    await settle()
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'child',
      q: undefined,
      page: 0,
      per_page: 25,
    })
    expect(desktopFolders(container, 'Project')[0].getAttribute('aria-current')).toBe('page')
    expect(api.remove).toHaveBeenCalledTimes(1)
  })

  it('clears the reader when the deleted folder is still the active one', async () => {
    api.folders.mockResolvedValue(hierarchy)
    await coldLoad()
    await act(async () => buttons(container.querySelector('nav')!, 'Work')[0].click())
    await settle()
    await menuAction('personalMail.folderActions', 'personalMail.deleteFolder')
    await click('common.delete')
    await settle()
    expect(api.remove).toHaveBeenCalledExactlyOnceWith('parent')
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'inbox',
      q: undefined,
      page: 0,
      per_page: 25,
    })
  })

  it('creates under the explicitly chosen parent and distinguishes same-name paths', async () => {
    api.folders.mockResolvedValue([
      { id: 'a', name: 'Alpha', unread: 0 },
      { id: 'b', name: 'Beta', unread: 0 },
      { id: 'a-box', name: 'Box', parent_id: 'a', unread: 0 },
      { id: 'b-box', name: 'Box', parent_id: 'b', unread: 0 },
    ])
    await coldLoad()
    await click('personalMail.createFolder')
    const parentSelect = document.querySelector('[aria-label="personalMail.folderParent"]')!
    await act(async () =>
      parentSelect.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true })),
    )
    const labels = [...document.querySelectorAll('[role="option"]')].map(
      (option) => option.textContent,
    )
    expect(labels).toContain('Alpha / Box')
    expect(labels).toContain('Beta / Box')
    await act(async () =>
      [...document.querySelectorAll<HTMLElement>('[role="option"]')]
        .find((option) => option.textContent === 'Beta / Box')!
        .click(),
    )
    await settle()
    await typeInput('#mail-folder-name', 'Nested')
    await click('common.save')
    expect(api.create).toHaveBeenCalledExactlyOnceWith({ name: 'Nested', parent_id: 'b-box' })
  })

  it('offers a localized top-level parent and sends null instead of the sentinel', async () => {
    api.folders.mockResolvedValue([
      { id: 'inbox', name: 'Inbox', role: 'inbox', unread: 0 },
      { id: 'work', name: 'Work', unread: 0 },
    ])
    await coldLoad()
    await click('personalMail.createFolder')
    const parentSelect = document.querySelector('[aria-label="personalMail.folderParent"]')!
    await act(async () =>
      parentSelect.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true })),
    )
    const rootOption = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(
      (option) => option.textContent === 'personalMail.folderParentRoot',
    )!
    await act(async () => rootOption.click())
    await settle()
    await typeInput('#mail-folder-name', 'Top')
    await click('common.save')
    expect(api.create).toHaveBeenCalledExactlyOnceWith({ name: 'Top', parent_id: null })
  })

  it('renames a nested folder without changing its native parent', async () => {
    api.folders.mockResolvedValue([
      { id: 'parent', name: 'Work', unread: 0 },
      { id: 'child', name: 'Project', parent_id: 'parent', unread: 0 },
    ])
    await coldLoad()
    await act(async () => buttons(container, 'Project')[0].click())
    await settle()
    await menuAction('personalMail.folderActions', 'personalMail.renameFolder')
    expect(document.querySelector<HTMLInputElement>('#mail-folder-name')!.value).toBe('Project')
    await typeInput('#mail-folder-name', 'Renamed')
    await click('common.save')
    expect(api.rename).toHaveBeenCalledExactlyOnceWith('child', {
      name: 'Renamed',
      parent_id: 'parent',
    })
  })

  it('moves a message to the folder chosen by native id in the hierarchy picker', async () => {
    api.folders.mockResolvedValue(hierarchy)
    await coldLoad()
    await click('Hello')
    await menuAction('personalMail.moreActions', 'personalMail.move')
    const destination = document.querySelector('[aria-label="personalMail.destination"]')!
    await chooseOption(destination, 'Work / Project')
    const dialog = document.querySelector('[role="dialog"]')!
    await act(async () => buttons(dialog, 'personalMail.move')[0].click())
    await settle()
    expect(api.change).toHaveBeenCalledExactlyOnceWith('message', {
      action: 'move',
      folder_id: 'child',
    })
  })

  it('keeps the chosen folder and an open editor across a folder refetch', async () => {
    api.folders.mockResolvedValue(hierarchy)
    await coldLoad()
    await act(async () => buttons(container, 'Project')[0].click())
    await settle()
    await click('personalMail.createFolder')
    expect(document.querySelector('#mail-folder-name')).not.toBeNull()
    await act(async () => {
      await client.invalidateQueries({ queryKey: ['mail-user', 'mail', 'folders'] })
    })
    await settle()
    expect(document.querySelector('#mail-folder-name')).not.toBeNull()
    expect(api.messages).toHaveBeenLastCalledWith({
      folder: 'child',
      q: undefined,
      page: 0,
      per_page: 25,
    })
  })

  it('performs each folder mutation exactly once', async () => {
    api.folders.mockResolvedValue(hierarchy)
    await coldLoad()
    await act(async () => buttons(container, 'Project')[0].click())
    await settle()
    await click('personalMail.createFolder')
    await typeInput('#mail-folder-name', 'Once')
    await click('common.save')
    expect(api.create).toHaveBeenCalledTimes(1)
    await menuAction('personalMail.folderActions', 'personalMail.renameFolder')
    await typeInput('#mail-folder-name', 'Twice')
    await click('common.save')
    expect(api.rename).toHaveBeenCalledTimes(1)
  })
})
