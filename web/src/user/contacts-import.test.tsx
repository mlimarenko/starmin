// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { LANGUAGE_STORAGE_KEY, findErrorMessage, translate } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { ContactsImportDialog } from './contacts-import'

// Read expected copy from the catalogue so the tests follow the i18n source of
// truth instead of freezing an English snapshot of it.
const en = (key: string, params?: Record<string, string | number>) => translate('en', key, params)
const enError = (code: string) => findErrorMessage('en', code) ?? code

const { importContacts } = vi.hoisted(() => ({ importContacts: vi.fn() }))
vi.mock('./contacts-api', () => ({ importContacts }))

const books = [
  {
    id: 'personal',
    name: 'Personal',
    is_default: true,
    description: null,
    is_subscribed: true,
    sort_order: 0,
  },
  {
    id: 'work',
    name: 'Work',
    is_default: false,
    description: null,
    is_subscribed: true,
    sort_order: 1,
  },
]
const content =
  'BEGIN:VCARD\r\nVERSION:4.0\r\nUID:example\r\nFN:Иван Example\r\nX-EXAMPLE:metadata\r\nEND:VCARD\r\n'

async function mount(availableBooks = books) {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  const onChanged = vi.fn()
  const onClose = vi.fn()
  await act(async () =>
    root.render(
      <I18nProvider>
        <ContactsImportDialog
          books={availableBooks}
          defaultBook="work"
          onChanged={onChanged}
          onClose={onClose}
        />
      </I18nProvider>,
    ),
  )
  return { root, onChanged, onClose }
}

async function chooseFile(size = content.length) {
  const file = new File([content], 'contacts.vcf', { type: 'text/vcard' })
  const read = vi.fn().mockResolvedValue(new TextEncoder().encode(content).buffer)
  Object.defineProperty(file, 'arrayBuffer', { value: read })
  Object.defineProperty(file, 'size', { value: size })
  const input = document.querySelector<HTMLInputElement>('#contacts-import-file')!
  Object.defineProperty(input, 'files', { value: [file], configurable: true })
  await act(async () => input.dispatchEvent(new Event('change', { bubbles: true })))
  return read
}

function submitButton() {
  return Array.from(document.querySelectorAll('button')).find(
    (button) => button.textContent === en('contacts.import'),
  )!
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  importContacts.mockReset().mockResolvedValue({ created: [{ id: 'new' }], failed: [] })
})
afterEach(() => {
  document.body.innerHTML = ''
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('ContactsImportDialog', () => {
  it('has one localized close action instead of duplicate identically named buttons', async () => {
    const { root } = await mount()
    try {
      const closeButtons = Array.from(document.querySelectorAll('button')).filter(
        (button) => button.textContent === en('common.close'),
      )
      expect(closeButtons).toHaveLength(1)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('requires confirmation and submits original bytes with the explicit destination once', async () => {
    const { root, onChanged } = await mount()
    try {
      await chooseFile()
      expect(importContacts).not.toHaveBeenCalled()
      await act(async () => submitButton().click())
      await vi.waitFor(() =>
        expect(document.querySelector('[role="status"]')?.textContent).toContain(
          en('contacts.importResult', { created: 1, failed: 0 }),
        ),
      )
      expect(importContacts).toHaveBeenCalledExactlyOnceWith(content, 'work')
      expect(onChanged).toHaveBeenCalledTimes(1)
      expect(submitButton().disabled).toBe(true)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('reports partial failures by translated code without exposing native messages or replaying', async () => {
    importContacts.mockResolvedValue({
      created: [{ id: 'new' }],
      failed: [{ index: 1, code: 'contact.import_invalid', message: 'private native content' }],
    })
    const { root } = await mount()
    try {
      await chooseFile()
      await act(async () => submitButton().click())
      await vi.waitFor(() =>
        expect(document.querySelector('[role="status"]')?.textContent).toContain(
          en('contacts.importResult', { created: 1, failed: 1 }),
        ),
      )
      expect(document.body.textContent).toContain(
        `${en('contacts.importFailure', { number: 2 })}: ${enError('contact.import_invalid')}`,
      )
      expect(document.body.textContent).not.toContain('private native content')
      await act(async () => submitButton().click())
      expect(importContacts).toHaveBeenCalledTimes(1)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('does not start or read a file when the selected destination no longer exists', async () => {
    const { root } = await mount([])
    try {
      const text = await chooseFile()
      expect(submitButton().disabled).toBe(true)
      await act(async () => submitButton().click())
      expect(importContacts).not.toHaveBeenCalled()
      expect(text).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('rejects an oversized file before reading its content or issuing a mutation', async () => {
    const { root } = await mount()
    try {
      const text = await chooseFile(1024 * 1024 + 1)
      await act(async () => submitButton().click())
      expect(document.querySelector('[role="alert"]')?.textContent).toContain(
        enError('contact.import_too_large'),
      )
      expect(text).not.toHaveBeenCalled()
      expect(importContacts).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('rejects invalid UTF-8 instead of silently importing replacement characters', async () => {
    const { root } = await mount()
    try {
      const prefix = new TextEncoder().encode('BEGIN:VCARD\r\nVERSION:4.0\r\nFN:')
      const suffix = new TextEncoder().encode('\r\nEND:VCARD\r\n')
      const bytes = new Uint8Array([...prefix, 0xff, ...suffix])
      const file = new File([bytes], 'invalid.vcf', { type: 'text/vcard' })
      Object.defineProperty(file, 'text', {
        value: vi.fn().mockResolvedValue(new TextDecoder().decode(bytes)),
      })
      Object.defineProperty(file, 'arrayBuffer', { value: vi.fn().mockResolvedValue(bytes.buffer) })
      const input = document.querySelector<HTMLInputElement>('#contacts-import-file')!
      Object.defineProperty(input, 'files', { value: [file], configurable: true })
      await act(async () => input.dispatchEvent(new Event('change', { bubbles: true })))
      await act(async () => submitButton().click())
      expect(importContacts).not.toHaveBeenCalled()
      expect(document.querySelector('[role="alert"]')?.textContent).toContain(
        enError('contact.import_invalid'),
      )
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('guards synchronous double clicks and closing while a mutation is in flight', async () => {
    let resolve!: (result: { created: unknown[]; failed: unknown[] }) => void
    importContacts.mockReturnValue(
      new Promise((finish) => {
        resolve = finish
      }),
    )
    const { root, onClose } = await mount()
    try {
      await chooseFile()
      const button = submitButton()
      await act(async () => {
        button.click()
        button.click()
      })
      expect(importContacts).toHaveBeenCalledTimes(1)
      const close = Array.from(document.querySelectorAll('button')).find(
        (item) => item.textContent === en('common.close'),
      )!
      expect(close.disabled).toBe(true)
      await act(async () => close.click())
      expect(onClose).not.toHaveBeenCalled()
      await act(async () => resolve({ created: [], failed: [] }))
      expect(submitButton().disabled).toBe(true)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('refreshes after an uncertain response but does not claim success or offer mutation retry', async () => {
    importContacts.mockRejectedValue({
      code: 'stalwart.unavailable',
      message: 'private upstream error',
    })
    const { root, onChanged } = await mount()
    try {
      await chooseFile()
      await act(async () => submitButton().click())
      await vi.waitFor(() => expect(document.querySelector('[role="alert"]')).not.toBeNull())
      expect(onChanged).toHaveBeenCalledTimes(1)
      expect(document.querySelector('[role="status"]')).toBeNull()
      expect(document.body.textContent).toContain(en('contacts.importNoReplay'))
      expect(document.body.textContent).not.toContain('private upstream error')
      expect(submitButton().disabled).toBe(true)
      expect(importContacts).toHaveBeenCalledTimes(1)
    } finally {
      await act(async () => root.unmount())
    }
  })
})
