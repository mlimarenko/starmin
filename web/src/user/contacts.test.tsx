// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { LANGUAGE_STORAGE_KEY, findErrorMessage, translate } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { downloadFile } from '@/lib/file-download'
import { toast } from 'sonner'

import { ContactsPage } from './contacts'

// Read expected copy from the catalogue so the tests follow the i18n source of
// truth instead of freezing an English snapshot of it.
const en = (key: string, params?: Record<string, string | number>) => translate('en', key, params)
const enError = (code: string) => findErrorMessage('en', code) ?? code

const api = vi.hoisted(() => ({
  listContacts: vi.fn(),
  listAddressBooks: vi.fn(),
  autocompleteContacts: vi.fn(),
  createContact: vi.fn(),
  updateContact: vi.fn(),
  deleteContact: vi.fn(),
  getContact: vi.fn(),
  importContacts: vi.fn(),
  exportContact: vi.fn(),
  createAddressBook: vi.fn(),
  updateAddressBook: vi.fn(),
  deleteAddressBook: vi.fn(),
}))

vi.mock('./contacts-api', () => api)
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }))
vi.mock('@/lib/file-download', () => ({ downloadFile: vi.fn() }))

const book = {
  id: 'b1',
  name: 'Personal',
  description: null,
  sort_order: 0,
  is_subscribed: true,
  is_default: true,
}

const jane = {
  id: 'c1',
  full_name: 'Jane Doe',
  organization: 'Example Org',
  primary_email: 'jane@example.org',
}

const john = {
  id: 'c2',
  full_name: 'John Smith',
  email: 'john@example.org',
}

const janeDetail = {
  id: 'c1',
  uid: 'urn:uuid:1',
  kind: 'individual',
  full_name: 'Jane Doe',
  given_name: 'Jane',
  surname: 'Doe',
  organization: 'Example Org',
  emails: ['jane@example.org'],
  phones: [],
  notes: null,
  address_book_ids: ['b1'],
}

let client: QueryClient
const originalScrollIntoView = Object.getOwnPropertyDescriptor(
  HTMLElement.prototype,
  'scrollIntoView',
)

function setInputValue(input: HTMLInputElement | HTMLTextAreaElement, value: string) {
  const prototype =
    input instanceof HTMLTextAreaElement
      ? window.HTMLTextAreaElement.prototype
      : window.HTMLInputElement.prototype
  const setter = Object.getOwnPropertyDescriptor(prototype, 'value')?.set
  setter?.call(input, value)
  input.dispatchEvent(new window.Event('input', { bubbles: true }))
}

function keydown(element: Element, key: string) {
  element.dispatchEvent(new window.KeyboardEvent('keydown', { key, bubbles: true }))
}

function buttonByText(scope: ParentNode, text: string) {
  return Array.from(scope.querySelectorAll('button')).find((button) =>
    button.textContent?.includes(text),
  )
}

/** The confirm action of the open alert dialog; its label changes to "Saving" while pending. */
function confirmAction() {
  return document.querySelector<HTMLButtonElement>(
    '[role="alertdialog"] [data-slot="alert-dialog-action"]',
  )!
}

async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

async function mount() {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider>
          <ContactsPage />
        </I18nProvider>
      </QueryClientProvider>,
    )
  })
  await settle()
  return { container, root }
}

function paginatedContacts() {
  api.listContacts.mockImplementation(async ({ position }: { position: number }) =>
    position === 0
      ? {
          items: [
            { ...jane, id: 'first' },
            { ...jane, id: 'second' },
          ],
          total: 3,
          position: 0,
          next_position: 2,
        }
      : { items: [{ ...jane, id: 'last' }], total: 3, position: 2, next_position: null },
  )
}

async function clickPage(container: ParentNode, label: string) {
  await act(async () => buttonByText(container, label)!.click())
  await settle()
}

beforeEach(() => {
  // jsdom has no layout scrolling; Radix Select still invokes the browser method.
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', {
    configurable: true,
    value: vi.fn(),
  })
  for (const fn of Object.values(api)) fn.mockReset()
  vi.mocked(downloadFile).mockReset()
  vi.mocked(toast.error).mockReset()
  vi.mocked(toast.success).mockReset()
  api.listAddressBooks.mockResolvedValue([book])
  api.listContacts.mockResolvedValue({ items: [jane], total: 1, position: 0, next_position: null })
  api.autocompleteContacts.mockResolvedValue([])
  api.getContact.mockResolvedValue(janeDetail)
  api.createContact.mockResolvedValue(janeDetail)
  api.updateContact.mockResolvedValue(janeDetail)
  api.deleteContact.mockResolvedValue(undefined)
  api.importContacts.mockResolvedValue({ created: [], failed: [] })
  api.createAddressBook.mockResolvedValue(book)
  api.updateAddressBook.mockResolvedValue(book)
  api.deleteAddressBook.mockResolvedValue(undefined)
  client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: Infinity }, mutations: { retry: false } },
  })
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  if (!('ResizeObserver' in globalThis)) {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    )
  }
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
})

afterEach(() => {
  if (originalScrollIntoView)
    Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', originalScrollIntoView)
  else Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView')
  client.clear()
  document.body.innerHTML = ''
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('ContactsPage', () => {
  it.each([
    ['create', 'success'],
    ['update', 'success'],
    ['create', 'failure'],
    ['update', 'failure'],
  ] as const)('protects the pending %s editor until %s', async (operation, outcome) => {
    let resolve!: (value: typeof janeDetail) => void
    let reject!: (reason: unknown) => void
    const mutation = operation === 'create' ? api.createContact : api.updateContact
    mutation.mockReturnValueOnce(
      new Promise((done, fail) => {
        resolve = done
        reject = fail
      }),
    )
    const { container, root } = await mount()
    try {
      await act(async () => {
        if (operation === 'create') buttonByText(container, en('contacts.new'))!.click()
        else
          container
            .querySelector<HTMLButtonElement>(
              `[aria-label="${en('contacts.editLabel', { name: 'Jane Doe' })}"]`,
            )!
            .click()
      })
      await settle()
      const dialog = document.querySelector<HTMLElement>('[role="dialog"]')!
      const name = dialog.querySelector<HTMLInputElement>('#contact-full-name')!
      await act(async () => setInputValue(name, 'Saved Person'))
      await act(async () => name.closest('form')!.requestSubmit())
      await settle()
      expect(mutation).toHaveBeenCalledTimes(1)
      expect(mutation.mock.calls[0].at(-1)).toEqual(
        expect.objectContaining({ full_name: 'Saved Person' }),
      )
      // Text, multi-value row actions, book membership and form actions all freeze.
      for (const control of dialog.querySelectorAll(
        'input, textarea, button:not([data-slot="dialog-close"])',
      )) {
        expect(control.matches(':disabled')).toBe(true)
      }
      const assertMounted = () => expect(document.querySelector('[role="dialog"]')).toBe(dialog)
      await act(async () => keydown(dialog, 'Escape'))
      assertMounted()
      await act(async () =>
        dialog.querySelector<HTMLButtonElement>('[data-slot="dialog-close"]')!.click(),
      )
      assertMounted()
      const outside = document.querySelector('[data-slot="dialog-overlay"]')!
      await act(async () => {
        outside.dispatchEvent(new window.MouseEvent('pointerdown', { bubbles: true, button: 0 }))
        outside.dispatchEvent(new window.MouseEvent('click', { bubbles: true }))
      })
      assertMounted()
      await act(async () => buttonByText(dialog, en('common.cancel'))!.click())
      assertMounted()
      await act(async () => name.closest('form')!.requestSubmit())
      expect(mutation).toHaveBeenCalledTimes(1)
      expect(name.value).toBe('Saved Person')
      if (outcome === 'success') {
        await act(async () => resolve(janeDetail))
        await settle()
        expect(document.querySelector('[role="dialog"]')).toBeNull()
        expect(toast.success).toHaveBeenCalledExactlyOnceWith(en('contacts.saved'))
      } else {
        await act(async () => reject({ code: 'contact.email_invalid', message: 'server said no' }))
        assertMounted()
        expect(dialog.querySelector('[role="alert"]')?.textContent).toBe(
          enError('contact.email_invalid'),
        )
        expect(toast.success).not.toHaveBeenCalled()
        for (const control of dialog.querySelectorAll('input, textarea, button')) {
          expect(control.matches(':disabled')).toBe(false)
        }
        await act(async () => setInputValue(name, 'Corrected Person'))
        expect(name.value).toBe('Corrected Person')
        await act(async () => {
          if (operation === 'create') {
            outside.dispatchEvent(
              new window.MouseEvent('pointerdown', { bubbles: true, button: 0 }),
            )
            outside.dispatchEvent(new window.MouseEvent('click', { bubbles: true }))
          } else {
            dialog.querySelector<HTMLButtonElement>('[data-slot="dialog-close"]')!.click()
          }
        })
        expect(document.querySelector('[role="dialog"]')).toBeNull()
      }
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('downloads native bytes once without refetching contacts or replaying mutations', async () => {
    let finish!: (value: Blob) => void
    api.exportContact.mockReturnValue(
      new Promise((resolve) => {
        finish = resolve
      }),
    )
    const { container, root } = await mount()
    try {
      const button = await vi.waitFor(() => {
        const found = container.querySelector<HTMLButtonElement>(
          `[aria-label="${en('contacts.exportLabel', { name: 'Jane Doe' })}"]`,
        )
        expect(found).not.toBeNull()
        return found!
      })
      const reads = api.listContacts.mock.calls.length
      await act(async () => {
        button.click()
        button.click()
      })
      expect(api.exportContact).toHaveBeenCalledExactlyOnceWith('c1', expect.any(AbortSignal))
      expect(button.disabled).toBe(true)
      const blob = new Blob(['BEGIN:VCARD\r\nFN:Jane Doe\r\nEND:VCARD\r\n'], { type: 'text/vcard' })
      await act(async () => finish(blob))
      expect(downloadFile).toHaveBeenCalledExactlyOnceWith(blob, 'contact.vcf')
      expect(button.disabled).toBe(false)
      expect(api.listContacts).toHaveBeenCalledTimes(reads)
      expect(api.importContacts).not.toHaveBeenCalled()
      expect(api.createContact).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('does not download a pending export after personal-view unmount', async () => {
    let finish!: (value: Blob) => void
    api.exportContact.mockReturnValue(
      new Promise((resolve) => {
        finish = resolve
      }),
    )
    const { container, root } = await mount()
    const button = await vi.waitFor(() => {
      const found = container.querySelector<HTMLButtonElement>(
        `[aria-label="${en('contacts.exportLabel', { name: 'Jane Doe' })}"]`,
      )
      expect(found).not.toBeNull()
      return found!
    })
    await act(async () => button.click())
    const signal = api.exportContact.mock.calls[0][1] as AbortSignal
    await act(async () => root.unmount())
    expect(signal.aborted).toBe(true)
    await act(async () => finish(new Blob(['private contact'])))
    expect(downloadFile).not.toHaveBeenCalled()
  })

  it('translates export failures without downloading an error body or starting mutations', async () => {
    api.exportContact.mockRejectedValue({
      code: 'contact.export_changed',
      message: 'private upstream error',
    })
    const { container, root } = await mount()
    try {
      const button = await vi.waitFor(() => {
        const found = container.querySelector<HTMLButtonElement>(
          `[aria-label="${en('contacts.exportLabel', { name: 'Jane Doe' })}"]`,
        )
        expect(found).not.toBeNull()
        return found!
      })
      await act(async () => button.click())
      await vi.waitFor(() =>
        expect(toast.error).toHaveBeenCalledExactlyOnceWith(enError('contact.export_changed')),
      )
      expect(downloadFile).not.toHaveBeenCalled()
      expect(button.disabled).toBe(false)
      expect(api.createContact).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('retries failed autocomplete after search loses focus without resetting the search', async () => {
    api.autocompleteContacts.mockRejectedValue({
      code: 'stalwart.unavailable',
      message: 'Unavailable',
    })
    const { container, root } = await mount()
    try {
      vi.useFakeTimers()
      const input = container.querySelector<HTMLInputElement>('#contacts-search')!
      await act(async () => {
        input.focus()
        setInputValue(input, 'Jane')
      })
      await act(async () => {
        await vi.advanceTimersByTimeAsync(600)
      })
      const calls = api.listContacts.mock.calls.length
      expect(api.autocompleteContacts).toHaveBeenCalledTimes(1)
      await act(async () => input.blur())
      const retry = buttonByText(container, en('common.retry'))
      expect(retry).toBeDefined()
      api.autocompleteContacts.mockResolvedValue([john])
      await act(async () => {
        retry!.click()
        await vi.advanceTimersByTimeAsync(1)
      })
      expect(api.autocompleteContacts).toHaveBeenCalledTimes(2)
      expect(api.autocompleteContacts).toHaveBeenLastCalledWith('Jane')
      expect(api.listContacts).toHaveBeenCalledTimes(calls)
      expect(api.listAddressBooks).toHaveBeenCalledTimes(1)
      expect(input.value).toBe('Jane')
      expect(container.querySelector('[role="alert"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
      vi.useRealTimers()
    }
  })
  it('confines an autocomplete failure to the search picker and keeps the contact list', async () => {
    api.autocompleteContacts.mockRejectedValue({
      code: 'stalwart.unavailable',
      message: 'Unavailable',
    })
    const { container, root } = await mount()
    try {
      const search = container.querySelector<HTMLInputElement>('#contacts-search')!
      await act(async () => {
        search.focus()
        setInputValue(search, 'jo')
      })
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 260))
      })
      await settle()
      // The optional autocomplete failure never blanks the actual contact list.
      expect(container.textContent).toContain('Jane Doe')
      expect(container.textContent).toContain(en('contacts.total', { count: 1 }))
      // Its message and recovery live inside the search picker, not the page.
      const picker = search.closest('div.relative')!
      expect(picker.querySelector('[role="alert"]')?.textContent).toContain(
        enError('stalwart.unavailable'),
      )
      expect(container.querySelector('section > [role="alert"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('recovers failed contacts and books through one explicit Retry without replaying writes', async () => {
    const unavailable = { code: 'stalwart.unavailable', message: 'Unavailable' }
    api.listContacts.mockRejectedValue(unavailable)
    api.listAddressBooks.mockRejectedValue(unavailable)
    const { container, root } = await mount()
    try {
      const retry = buttonByText(container, en('common.retry'))
      expect(retry).toBeDefined()
      expect(retry!.type).toBe('button')
      expect(api.listContacts).toHaveBeenCalledTimes(1)
      expect(api.listAddressBooks).toHaveBeenCalledTimes(1)
      api.listContacts.mockResolvedValue({
        items: [jane],
        total: 1,
        position: 0,
        next_position: null,
      })
      api.listAddressBooks.mockResolvedValue([book])
      await act(async () => retry!.click())
      await settle()
      expect(api.listContacts).toHaveBeenCalledTimes(2)
      expect(api.listAddressBooks).toHaveBeenCalledTimes(2)
      expect(api.autocompleteContacts).not.toHaveBeenCalled()
      expect(container.textContent).toContain('Jane Doe')
      expect(container.querySelector('[role="alert"]')).toBeNull()
      for (const method of [
        api.createContact,
        api.updateContact,
        api.deleteContact,
        api.importContacts,
      ])
        expect(method).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('retries a failed contact page without resetting position or reloading successful books', async () => {
    paginatedContacts()
    const { container, root } = await mount()
    try {
      await clickPage(container, en('common.next'))
      api.listContacts.mockRejectedValue({ code: 'stalwart.unavailable', message: 'Unavailable' })
      await act(async () => {
        await client.invalidateQueries({ queryKey: ['mail-user', 'contacts', 'list'] })
      })
      await settle()
      const retry = buttonByText(container, en('common.retry'))
      expect(retry).toBeDefined()
      const previousCalls = api.listContacts.mock.calls.length
      paginatedContacts()
      await act(async () => retry!.click())
      await settle()
      expect(api.listContacts).toHaveBeenCalledTimes(previousCalls + 1)
      expect(api.listContacts).toHaveBeenLastCalledWith(expect.objectContaining({ position: 2 }))
      expect(buttonByText(container, en('common.previous'))!.disabled).toBe(false)
      expect(api.listAddressBooks).toHaveBeenCalledTimes(1)
      expect(container.querySelector('[role="alert"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('retries only failed books while keeping the successful contact rows', async () => {
    api.listAddressBooks.mockRejectedValue({ code: 'stalwart.unavailable', message: 'Unavailable' })
    const { container, root } = await mount()
    try {
      expect(container.textContent).toContain('Jane Doe')
      const retry = buttonByText(container, en('common.retry'))
      expect(retry).toBeDefined()
      api.listAddressBooks.mockResolvedValue([book])
      await act(async () => retry!.click())
      await settle()
      expect(api.listAddressBooks).toHaveBeenCalledTimes(2)
      expect(api.listContacts).toHaveBeenCalledTimes(1)
      expect(container.textContent).toContain('Jane Doe')
      expect(container.querySelector('[role="alert"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('does not cancel or duplicate a pending manual retry of cached failed rows', async () => {
    const { container, root } = await mount()
    try {
      api.listContacts.mockRejectedValue({ code: 'stalwart.unavailable', message: 'Unavailable' })
      await act(async () => {
        await client.invalidateQueries({ queryKey: ['mail-user', 'contacts', 'list'] })
      })
      await settle()
      const calls = api.listContacts.mock.calls.length
      let complete!: (value: unknown) => void
      api.listContacts.mockImplementation(
        () =>
          new Promise((resolve) => {
            complete = resolve
          }),
      )
      await clickPage(container, en('common.retry'))
      await clickPage(container, en('common.retry'))
      expect(api.listContacts).toHaveBeenCalledTimes(calls + 1)
      expect(container.textContent).toContain('Jane Doe')
      await act(async () => complete({ items: [jane], total: 1, position: 0, next_position: null }))
      await settle()
      expect(container.querySelector('[role="alert"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('does not assert missing address books in an editor when their read fails', async () => {
    api.listAddressBooks.mockRejectedValue({ code: 'stalwart.unavailable', message: 'Unavailable' })
    const { container, root } = await mount()
    try {
      await act(async () => buttonByText(container, en('contacts.new'))!.click())
      const dialog = document.querySelector('[role="dialog"]')!
      expect(dialog).not.toBeNull()
      expect(dialog.textContent).not.toContain(en('contacts.noBooks'))
      expect(dialog.querySelector('[role="alert"]')).not.toBeNull()
      expect(dialog.querySelector<HTMLButtonElement>('button[type="submit"]')?.disabled).toBe(true)
      await act(async () => {
        setInputValue(dialog.querySelector<HTMLInputElement>('#contact-full-name')!, 'Draft name')
        dialog
          .querySelector('form')!
          .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
      })
      expect(api.createContact).not.toHaveBeenCalled()
      api.listAddressBooks.mockResolvedValue([])
      const retry = buttonByText(dialog, en('common.retry'))!
      expect(retry.type).toBe('button')
      await act(async () => retry.click())
      await settle()
      expect(dialog.textContent).toContain(en('contacts.noBooks'))
      expect(dialog.querySelector<HTMLInputElement>('#contact-full-name')?.value).toBe('Draft name')
      expect(api.createContact).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('does not assert empty contacts or a zero total while the first list is pending', async () => {
    let complete!: (value: unknown) => void
    api.listContacts.mockImplementation(
      () =>
        new Promise((resolve) => {
          complete = resolve
        }),
    )
    const { container, root } = await mount()
    try {
      expect(container.textContent).not.toContain(en('contacts.empty'))
      expect(container.textContent).not.toContain(en('contacts.total', { count: 0 }))
      await act(async () => complete({ items: [], total: 0, position: 0, next_position: null }))
      await settle()
      expect(container.textContent).toContain(en('contacts.empty'))
      expect(container.textContent).toContain(en('contacts.total', { count: 0 }))
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('keeps pending address books distinct from a successful empty list in the editor', async () => {
    let complete!: (value: unknown) => void
    api.listAddressBooks.mockImplementation(
      () =>
        new Promise((resolve) => {
          complete = resolve
        }),
    )
    const { container, root } = await mount()
    try {
      await act(async () => buttonByText(container, en('contacts.new'))!.click())
      const dialog = document.querySelector('[role="dialog"]')!
      expect(dialog.querySelector('[role="status"]')).not.toBeNull()
      expect(dialog.textContent).not.toContain(en('contacts.noBooks'))
      await act(async () => complete([]))
      await settle()
      expect(dialog.textContent).toContain(en('contacts.noBooks'))
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('does not assert empty contacts or a zero total after a failed list read', async () => {
    api.listContacts.mockRejectedValue({ code: 'stalwart.unavailable', message: 'Unavailable' })
    const { container, root } = await mount()
    try {
      expect(container.querySelector('[role="alert"]')).not.toBeNull()
      expect(container.textContent).not.toContain(en('contacts.empty'))
      expect(container.textContent).not.toContain(en('contacts.total', { count: 0 }))
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('asserts empty contacts and zero total only after a successful empty list', async () => {
    api.listContacts.mockResolvedValue({ items: [], total: 0, position: 0, next_position: null })
    const { container, root } = await mount()
    try {
      expect(container.textContent).toContain(en('contacts.empty'))
      expect(container.textContent).toContain(en('contacts.total', { count: 0 }))
      api.listContacts.mockRejectedValue({ code: 'stalwart.unavailable', message: 'Unavailable' })
      await act(async () => {
        await client.invalidateQueries({ queryKey: ['mail-user', 'contacts'] })
      })
      await settle()
      expect(container.querySelector('[role="alert"]')).not.toBeNull()
      expect(container.textContent).not.toContain(en('contacts.empty'))
      expect(container.textContent).not.toContain(en('contacts.total', { count: 0 }))
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('uses capped native positions for next and previous instead of assuming 200 rows', async () => {
    paginatedContacts()
    const { container, root } = await mount()
    try {
      expect(buttonByText(container, en('common.previous'))?.disabled).toBe(true)
      await clickPage(container, en('common.next'))
      expect(api.listContacts).toHaveBeenLastCalledWith({
        q: undefined,
        address_book: undefined,
        position: 2,
      })
      expect(container.querySelectorAll('tbody tr')).toHaveLength(1)
      expect(buttonByText(container, en('common.next'))?.disabled).toBe(true)
      expect(buttonByText(container, en('common.previous'))?.disabled).toBe(false)
      await clickPage(container, en('common.previous'))
      expect(api.listContacts).toHaveBeenLastCalledWith({
        q: undefined,
        address_book: undefined,
        position: 0,
      })
      expect(container.querySelectorAll('tbody tr')).toHaveLength(2)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('disables navigation while the native page request is pending', async () => {
    paginatedContacts()
    const { container, root } = await mount()
    let release!: (value: unknown) => void
    api.listContacts.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          release = resolve
        }),
    )
    try {
      await clickPage(container, en('common.next'))
      expect(buttonByText(container, en('common.next'))?.disabled).toBe(true)
      expect(buttonByText(container, en('common.previous'))?.disabled).toBe(true)
      await act(async () => release({ items: [jane], total: 3, position: 2, next_position: null }))
      await settle()
      expect(buttonByText(container, en('common.previous'))?.disabled).toBe(false)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('resets search and address-book filters to the first native position', async () => {
    paginatedContacts()
    const { container, root } = await mount()
    try {
      await clickPage(container, en('common.next'))
      await act(async () =>
        setInputValue(container.querySelector<HTMLInputElement>('#contacts-search')!, 'same'),
      )
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 320))
      })
      await settle()
      expect(api.listContacts).toHaveBeenLastCalledWith({
        q: 'same',
        address_book: undefined,
        position: 0,
      })
      await clickPage(container, en('common.next'))
      const select = container.querySelector(`[aria-label="${en('contacts.addressBooks')}"]`)!
      await act(async () => keydown(select, 'Enter'))
      const option = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]')).find(
        (option) => option.textContent === 'Personal',
      )!
      await act(async () => option.click())
      await settle()
      expect(api.listContacts).toHaveBeenLastCalledWith({
        q: 'same',
        address_book: 'b1',
        position: 0,
      })
      expect(buttonByText(container, en('common.previous'))?.disabled).toBe(true)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('edits and deletes the last page contact and resets after successful mutations', async () => {
    paginatedContacts()
    api.getContact.mockResolvedValue({ ...janeDetail, id: 'last' })
    const { container, root } = await mount()
    try {
      await clickPage(container, en('common.next'))
      await act(async () =>
        container
          .querySelector<HTMLButtonElement>(
            `[aria-label="${en('contacts.editLabel', { name: 'Jane Doe' })}"]`,
          )!
          .click(),
      )
      await settle()
      expect(api.getContact).toHaveBeenCalledWith('last')
      await act(async () =>
        document
          .querySelector<HTMLInputElement>('#contact-full-name')!
          .closest('form')!
          .requestSubmit(),
      )
      await settle()
      expect(api.updateContact).toHaveBeenCalledWith(
        'last',
        expect.objectContaining({ full_name: 'Jane Doe' }),
      )
      expect(api.listContacts).toHaveBeenLastCalledWith(expect.objectContaining({ position: 0 }))
      await clickPage(container, en('common.next'))
      await act(async () =>
        container
          .querySelector<HTMLButtonElement>(
            `[aria-label="${en('contacts.deleteLabel', { name: 'Jane Doe' })}"]`,
          )!
          .click(),
      )
      await act(async () => buttonByText(document, en('common.delete'))!.click())
      await settle()
      expect(api.deleteContact).toHaveBeenCalledWith('last')
      expect(api.listContacts).toHaveBeenLastCalledWith(expect.objectContaining({ position: 0 }))
      expect(buttonByText(container, en('common.previous'))?.disabled).toBe(true)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('recovers to position zero when native reports an empty out-of-range page', async () => {
    paginatedContacts()
    const { container, root } = await mount()
    api.listContacts.mockResolvedValueOnce({
      items: [],
      total: 2,
      position: 0,
      next_position: null,
    })
    try {
      await clickPage(container, en('common.next'))
      await settle()
      expect(api.listContacts).toHaveBeenLastCalledWith(expect.objectContaining({ position: 0 }))
      expect(container.querySelectorAll('tbody tr')).toHaveLength(2)
      expect(buttonByText(container, en('common.previous'))?.disabled).toBe(true)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('offers the next page when 201 identical contacts match the same search', async () => {
    api.listContacts.mockResolvedValue({
      items: Array.from({ length: 200 }, (_, index) => ({ ...jane, id: `c${index}` })),
      total: 201,
      position: 0,
      next_position: 200,
    })
    const { container, root } = await mount()
    try {
      const next = buttonByText(container, en('common.next'))
      expect(next, 'the contact beyond the first 200 must be reachable').toBeDefined()
      expect(next?.disabled).toBe(false)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('caches personal contacts only under the mail-user scope and shows translated labels', async () => {
    const { container, root } = await mount()
    try {
      expect(api.listAddressBooks).toHaveBeenCalledTimes(1)
      expect(api.listContacts).toHaveBeenCalledWith({
        q: undefined,
        address_book: undefined,
        position: 0,
      })
      // Logout erases every query keyed under ['mail-user', ...].
      const keys = client
        .getQueryCache()
        .getAll()
        .map((query) => query.queryKey)
      expect(keys.length).toBeGreaterThan(0)
      expect(keys.every((key) => key[0] === 'mail-user')).toBe(true)
      expect(keys.some((key) => key[1] === 'contacts')).toBe(true)

      expect(container.querySelector('#contacts-title')?.textContent).toBe(en('contacts.title'))
      expect(container.textContent).toContain(en('contacts.description'))
      expect(container.querySelector<HTMLInputElement>('#contacts-search')?.placeholder).toBe(
        en('contacts.searchPlaceholder'),
      )
      expect(container.textContent).toContain('Jane Doe')
      expect(container.textContent).toContain('jane@example.org')
      // contacts.total uses the catalogue's {{count}} parameter.
      expect(container.textContent).toContain(en('contacts.total', { count: 1 }))
      expect(
        container.querySelector(`[aria-label="${en('contacts.editLabel', { name: 'Jane Doe' })}"]`),
      ).not.toBeNull()
      expect(
        container.querySelector(
          `[aria-label="${en('contacts.deleteLabel', { name: 'Jane Doe' })}"]`,
        ),
      ).not.toBeNull()
      expect(container.querySelector('th')?.getAttribute('scope')).toBe('col')
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('searches through the native text filter after typing', async () => {
    const { container, root } = await mount()
    try {
      const search = container.querySelector<HTMLInputElement>('#contacts-search')
      expect(search?.getAttribute('role')).toBe('combobox')
      await act(async () => {
        setInputValue(search!, 'jane')
      })
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 320))
      })
      await settle()
      expect(api.listContacts).toHaveBeenCalledWith(expect.objectContaining({ q: 'jane' }))
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('selects an autocomplete suggestion with the keyboard', async () => {
    api.autocompleteContacts.mockResolvedValue([john])
    const { container, root } = await mount()
    try {
      const search = container.querySelector<HTMLInputElement>('#contacts-search')!
      await act(async () => {
        search.focus()
        setInputValue(search, 'jo')
      })
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 260))
      })
      await settle()
      const option = container.querySelector('#contact-suggestion-0')
      expect(option?.textContent).toContain('John Smith')

      await act(async () => {
        keydown(search, 'ArrowDown')
      })
      expect(option?.getAttribute('aria-selected')).toBe('true')
      await act(async () => {
        keydown(search, 'Enter')
      })
      expect(search.value).toBe('John Smith')
      expect(search.getAttribute('aria-expanded')).toBe('false')
      expect(search.hasAttribute('aria-activedescendant')).toBe(false)
      expect(container.querySelector('[role="listbox"]')).toBeNull()

      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 320))
      })
      await settle()
      expect(api.listContacts).toHaveBeenCalledWith(expect.objectContaining({ q: 'John Smith' }))
      expect(container.querySelector('[role="listbox"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it.each(['blur', 'Escape'])(
    'dismisses autocomplete on %s without reopening on refresh',
    async (action) => {
      api.autocompleteContacts.mockResolvedValue([john])
      const { container, root } = await mount()
      try {
        const search = container.querySelector<HTMLInputElement>('#contacts-search')!
        await act(async () => {
          search.focus()
          setInputValue(search, 'jo')
        })
        await act(async () => {
          await new Promise((resolve) => setTimeout(resolve, 260))
        })
        await settle()
        expect(container.querySelector('[role="listbox"]')).not.toBeNull()
        await act(async () => keydown(search, 'ArrowDown'))
        await act(async () => {
          if (action === 'blur') buttonByText(container, en('contacts.new'))!.focus()
          else keydown(search, 'Escape')
        })
        expect(search.getAttribute('aria-expanded')).toBe('false')
        expect(search.hasAttribute('aria-activedescendant')).toBe(false)
        expect(container.querySelector('[role="listbox"]')).toBeNull()
        await act(async () => {
          client.setQueryData(['mail-user', 'contacts', 'autocomplete', 'jo'], [john])
        })
        await settle()
        expect(container.querySelector('[role="listbox"]')).toBeNull()
        expect(search.value).toBe('jo')

        await act(async () => {
          if (action === 'blur') search.focus()
          else keydown(search, 'ArrowDown')
        })
        expect(search.getAttribute('aria-expanded')).toBe('true')
        expect(container.querySelector('[role="listbox"]')).not.toBeNull()
      } finally {
        await act(async () => root.unmount())
      }
    },
  )

  it('keeps input focus during pointer selection and closes the suggestions', async () => {
    api.autocompleteContacts.mockResolvedValue([john])
    const { container, root } = await mount()
    try {
      const search = container.querySelector<HTMLInputElement>('#contacts-search')!
      await act(async () => {
        search.focus()
        setInputValue(search, 'jo')
      })
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 260))
      })
      await settle()
      const option = container.querySelector<HTMLElement>('#contact-suggestion-0')!
      const down = new window.Event('pointerdown', { bubbles: true, cancelable: true })
      await act(async () => {
        option.dispatchEvent(down)
        option.click()
      })
      expect(down.defaultPrevented).toBe(true)
      expect(document.activeElement).toBe(search)
      expect(search.value).toBe('John Smith')
      expect(search.getAttribute('aria-expanded')).toBe('false')
      expect(container.querySelector('[role="listbox"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('creates a contact with a numbered email field and deletes after confirmation', async () => {
    const { container, root } = await mount()
    try {
      await act(async () => {
        buttonByText(container, en('contacts.new'))!.click()
      })
      const name = document.querySelector<HTMLInputElement>('#contact-full-name')
      expect(name).not.toBeNull()
      // contacts.emailNumber uses the catalogue's {{number}} parameter.
      expect(
        document.querySelector(`[aria-label="${en('contacts.emailNumber', { number: 1 })}"]`),
      ).not.toBeNull()
      await act(async () => {
        setInputValue(name!, 'New Person')
      })
      await act(async () => {
        name!.closest('form')!.requestSubmit()
      })
      expect(api.createContact).toHaveBeenCalledWith(
        expect.objectContaining({
          full_name: 'New Person',
          address_book_ids: ['b1'],
          emails: [],
          phones: [],
        }),
      )
      await settle()

      const deleteButton = container.querySelector<HTMLButtonElement>(
        `[aria-label="${en('contacts.deleteLabel', { name: 'Jane Doe' })}"]`,
      )
      expect(deleteButton).not.toBeNull()
      await act(async () => {
        deleteButton!.click()
      })
      const confirm = buttonByText(document, en('common.delete'))
      expect(confirm).toBeDefined()
      await act(async () => {
        confirm!.click()
        await Promise.resolve()
      })
      expect(api.deleteContact).toHaveBeenCalledWith('c1')
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('sends the unchanged arrays when editing, so native entry ids are kept', async () => {
    const { container, root } = await mount()
    try {
      const editButton = container.querySelector<HTMLButtonElement>(
        `[aria-label="${en('contacts.editLabel', { name: 'Jane Doe' })}"]`,
      )
      expect(editButton).not.toBeNull()
      await act(async () => {
        editButton!.click()
      })
      await settle()
      const name = document.querySelector<HTMLInputElement>('#contact-full-name')
      expect(name?.value).toBe('Jane Doe')
      await act(async () => {
        name!.closest('form')!.requestSubmit()
      })
      // The form round-trips the values it was given unchanged; the backend then
      // matches native entries by value and preserves their ids and metadata.
      expect(api.updateContact).toHaveBeenCalledWith('c1', {
        full_name: 'Jane Doe',
        given_name: 'Jane',
        surname: 'Doe',
        organization: 'Example Org',
        emails: ['jane@example.org'],
        phones: [],
        notes: null,
        uid: 'urn:uuid:1',
        address_book_ids: ['b1'],
      })
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('sends explicit null when the organization and notes are cleared', async () => {
    const withFields = { ...janeDetail, organization: 'Example Org', notes: 'Hello' }
    api.getContact.mockResolvedValue(withFields)
    const { container, root } = await mount()
    try {
      const editButton = container.querySelector<HTMLButtonElement>(
        `[aria-label="${en('contacts.editLabel', { name: 'Jane Doe' })}"]`,
      )
      await act(async () => {
        editButton!.click()
      })
      await settle()
      const organization = document.querySelector<HTMLInputElement>('#contact-organization')!
      const notes = document.querySelector<HTMLTextAreaElement>('#contact-notes')!
      expect(organization.value).toBe('Example Org')
      await act(async () => {
        setInputValue(organization, '')
        setInputValue(notes, '')
      })
      await act(async () => {
        organization.closest('form')!.requestSubmit()
      })
      expect(api.updateContact).toHaveBeenCalledWith(
        'c1',
        expect.objectContaining({ organization: null, notes: null }),
      )
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('shows the translated message for a rejected change', async () => {
    api.createContact.mockRejectedValueOnce({
      code: 'contact.email_invalid',
      message: 'server said no',
    })
    const { container, root } = await mount()
    try {
      await act(async () => {
        buttonByText(container, en('contacts.new'))!.click()
      })
      const name = document.querySelector<HTMLInputElement>('#contact-full-name')!
      await act(async () => {
        setInputValue(name, 'New Person')
      })
      await act(async () => {
        name.closest('form')!.requestSubmit()
      })
      const alert = document.querySelector('[role="alert"]')
      expect(alert?.textContent).toBe(enError('contact.email_invalid'))
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('shows an address-book delete failure inside its own dialog, not the create form behind it', async () => {
    api.deleteAddressBook.mockRejectedValueOnce({
      code: 'stalwart.unavailable',
      message: 'Unavailable',
    })
    const { container, root } = await mount()
    try {
      await act(async () => buttonByText(container, en('contacts.manageBooks'))!.click())
      const manager = document.querySelector('[role="dialog"]')!
      await act(async () =>
        manager
          .querySelector<HTMLButtonElement>(
            `[aria-label="${en('contacts.books.deleteLabel', { name: 'Personal' })}"]`,
          )!
          .click(),
      )
      const confirmDialog = document.querySelector('[role="alertdialog"]')!
      // The confirmation has no error until the deletion is attempted.
      expect(confirmDialog.querySelector('[role="alert"]')).toBeNull()

      await act(async () => confirmAction().click())
      await settle()
      expect(api.deleteAddressBook).toHaveBeenCalledTimes(1)
      const failure = confirmDialog.querySelector('[role="alert"]')
      expect(failure?.textContent).toBe(enError('stalwart.unavailable'))
      // One owner per operation: the create form behind the dialog stays clean.
      expect(manager.querySelector('[role="alert"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('does not repeat an address-book deletion while pending and retries after a failure', async () => {
    let rejectDelete!: (reason: unknown) => void
    api.deleteAddressBook.mockImplementationOnce(
      () =>
        new Promise<void>((_resolve, reject) => {
          rejectDelete = reject
        }),
    )
    const { container, root } = await mount()
    try {
      await act(async () => buttonByText(container, en('contacts.manageBooks'))!.click())
      const manager = document.querySelector('[role="dialog"]')!
      await act(async () =>
        manager
          .querySelector<HTMLButtonElement>(
            `[aria-label="${en('contacts.books.deleteLabel', { name: 'Personal' })}"]`,
          )!
          .click(),
      )
      const confirmDialog = document.querySelector('[role="alertdialog"]')!

      await act(async () => confirmAction().click())
      expect(api.deleteAddressBook).toHaveBeenCalledTimes(1)
      expect(confirmAction().disabled).toBe(true)
      await act(async () => confirmAction().click())
      expect(api.deleteAddressBook).toHaveBeenCalledTimes(1)

      await act(async () => {
        rejectDelete({ code: 'stalwart.unavailable', message: 'Unavailable' })
        await Promise.resolve()
      })
      expect(confirmDialog.querySelector('[role="alert"]')?.textContent).toBe(
        enError('stalwart.unavailable'),
      )
      expect(confirmAction().disabled).toBe(false)

      // The failure is recoverable: a second confirmation retries the deletion.
      await act(async () => confirmAction().click())
      await settle()
      expect(api.deleteAddressBook).toHaveBeenCalledTimes(2)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('confines an address-book rename failure to its own row and recovers in place', async () => {
    api.updateAddressBook.mockRejectedValueOnce({
      code: 'address_book.rejected',
      message: 'Unavailable',
    })
    const { container, root } = await mount()
    try {
      await act(async () => buttonByText(container, en('contacts.manageBooks'))!.click())
      const manager = document.querySelector('[role="dialog"]')!
      const renameLabel = en('contacts.books.renameLabel', { name: 'Personal' })
      await act(async () =>
        manager.querySelector<HTMLButtonElement>(`[aria-label="${renameLabel}"]`)!.click(),
      )
      const input = manager.querySelector<HTMLInputElement>(
        `input[aria-label="${en('contacts.books.name')}"]`,
      )!
      await act(async () => setInputValue(input, 'Friends'))
      await act(async () => input.closest('form')!.requestSubmit())
      await settle()
      expect(api.updateAddressBook).toHaveBeenCalledTimes(1)
      // The failure belongs to the renamed row, not to the create form behind it.
      const row = manager.querySelector('li')!
      expect(row.querySelector('[role="alert"]')?.textContent).toBe(
        enError('address_book.rejected'),
      )
      expect(manager.querySelectorAll('[role="alert"]')).toHaveLength(1)
      // The row stays open with the edited value so the rename can be retried.
      expect(input.value).toBe('Friends')
      api.updateAddressBook.mockResolvedValueOnce({ ...book, name: 'Friends' })
      await act(async () => input.closest('form')!.requestSubmit())
      await settle()
      expect(api.updateAddressBook).toHaveBeenCalledTimes(2)
      expect(manager.querySelector('[role="alert"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('does not send a second address-book rename while one is pending', async () => {
    let finish!: () => void
    api.updateAddressBook.mockImplementation(
      () =>
        new Promise((resolve) => {
          finish = () => resolve({ ...book, name: 'Friends' })
        }),
    )
    const { container, root } = await mount()
    try {
      await act(async () => buttonByText(container, en('contacts.manageBooks'))!.click())
      const manager = document.querySelector('[role="dialog"]')!
      const renameLabel = en('contacts.books.renameLabel', { name: 'Personal' })
      await act(async () =>
        manager.querySelector<HTMLButtonElement>(`[aria-label="${renameLabel}"]`)!.click(),
      )
      const input = manager.querySelector<HTMLInputElement>(
        `input[aria-label="${en('contacts.books.name')}"]`,
      )!
      const form = input.closest('form')!
      await act(async () => setInputValue(input, 'Friends'))
      await act(async () => {
        form.requestSubmit()
        form.requestSubmit()
      })
      expect(api.updateAddressBook).toHaveBeenCalledTimes(1)
      // Neither the input nor Cancel may discard the in-flight rename.
      expect(input.disabled).toBe(true)
      expect(buttonByText(manager, en('common.cancel'))!.disabled).toBe(true)
      await act(async () => finish())
      await settle()
      expect(manager.querySelector('[role="alert"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })
})
