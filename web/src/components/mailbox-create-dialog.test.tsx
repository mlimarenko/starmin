// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { LANGUAGE_STORAGE_KEY, formatError, translate } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { MailboxCreateDialog } from './mailbox-create-dialog'

const api = vi.hoisted(() => ({ createAccount: vi.fn(), domains: vi.fn() }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  ...api,
}))
vi.mock('sonner', () => ({ toast: { success: vi.fn() } }))

const en = (key: string) => translate('en', key)
let root: Root
let client: QueryClient
let container: HTMLDivElement
const closed = vi.fn()
const originalScrollIntoView = Object.getOwnPropertyDescriptor(
  HTMLElement.prototype,
  'scrollIntoView',
)

function Host() {
  const [open, setOpen] = useState(true)
  return open ? (
    <MailboxCreateDialog
      onClose={() => {
        closed()
        setOpen(false)
      }}
    />
  ) : null
}

async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

function button(text: string) {
  return Array.from(document.querySelectorAll('button')).find((item) => item.textContent === text)!
}

function input(id: string) {
  return document.getElementById(`new-mailbox-${id}`) as HTMLInputElement
}

function outside() {
  document.querySelector('[data-slot="dialog-overlay"]')!.dispatchEvent(
    Object.assign(new MouseEvent('pointerdown', { bubbles: true, button: 0 }), {
      pointerType: 'mouse',
    }),
  )
  document
    .querySelector('[data-slot="dialog-overlay"]')!
    .dispatchEvent(new MouseEvent('click', { bubbles: true }))
}

async function fill() {
  await act(async () => {
    for (const [id, value] of [
      ['address', 'sample'],
      ['description', 'Recoverable notes'],
      ['quota', '2'],
      ['password', 'synthetic-password'],
    ]) {
      const element = input(id)
      const prototype =
        id === 'description' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype
      Object.getOwnPropertyDescriptor(prototype, 'value')!.set!.call(element, value)
      element.dispatchEvent(new Event('input', { bubbles: true }))
    }
    document
      .querySelector<HTMLButtonElement>('[role="combobox"]')!
      .dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))
  })
  await act(async () => document.querySelector<HTMLElement>('[role="option"]')!.click())
}

async function submit() {
  await act(async () =>
    document
      .querySelector('form')!
      .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
  )
  await settle()
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  // Radix scrolls focused Select items; jsdom has no layout implementation.
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', {
    configurable: true,
    value: vi.fn(),
  })
  api.domains.mockResolvedValue([{ id: 'domain', name: 'example.org' }])
  client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider>
          <Host />
        </I18nProvider>
      </QueryClientProvider>,
    ),
  )
  await settle()
})

afterEach(async () => {
  await act(async () => root.unmount())
  client.clear()
  container.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  if (originalScrollIntoView)
    Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', originalScrollIntoView)
  else delete (HTMLElement.prototype as Partial<HTMLElement>).scrollIntoView
})

it('blocks pending dismissal and edits, preserves rejected input, and permits retry success', async () => {
  let reject!: (error: Error) => void
  api.createAccount.mockReturnValueOnce(
    new Promise((_, fail) => {
      reject = fail
    }),
  )
  await fill()
  await submit()
  expect(api.createAccount.mock.calls[0][0]).toEqual({
    email: 'sample@example.org',
    description: 'Recoverable notes',
    quota_bytes: 2147483648,
    password: 'synthetic-password',
  })
  for (const element of document.querySelectorAll<HTMLInputElement | HTMLButtonElement>(
    'input, textarea, [role="combobox"]',
  ))
    expect(element.disabled).toBe(true)
  expect(button(en('mailboxes.generate')).disabled).toBe(true)
  expect(button(en('common.cancel')).disabled).toBe(true)
  await act(async () => {
    button(en('common.cancel')).click()
    button('Close').click()
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    outside()
  })
  expect(closed).not.toHaveBeenCalled()
  expect(document.querySelector('[role="dialog"]')).not.toBeNull()
  await submit()
  expect(api.createAccount).toHaveBeenCalledTimes(1)
  await act(async () => reject(new Error('Request rejected')))
  await settle()
  expect(document.querySelector('[role="alert"]')?.textContent).toBe(
    formatError(new Error('Request rejected'), 'en'),
  )
  expect(input('address').value).toBe('sample')
  expect(input('description').value).toBe('Recoverable notes')
  expect(input('quota').value).toBe('2')
  expect(input('password').value).toBe('synthetic-password')
  expect(input('address').disabled).toBe(false)
  expect(button(en('common.cancel')).disabled).toBe(false)
  api.createAccount.mockResolvedValueOnce({ id: 'created' })
  await submit()
  expect(api.createAccount).toHaveBeenCalledTimes(2)
  expect(closed).toHaveBeenCalledTimes(1)
  expect(document.querySelector('[role="dialog"]')).toBeNull()
})

it.each(['cancel', 'close', 'escape', 'outside'])(
  'restores %s dismissal after rejection',
  async (route) => {
    api.createAccount.mockRejectedValueOnce(new Error('Request rejected'))
    await fill()
    await submit()
    await act(async () => {
      if (route === 'cancel') button(en('common.cancel')).click()
      if (route === 'close') button('Close').click()
      if (route === 'escape')
        document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
      if (route === 'outside') outside()
    })
    expect(closed).toHaveBeenCalledTimes(1)
  },
)
