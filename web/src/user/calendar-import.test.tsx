// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { CalendarImportDialog } from './calendar-import'
import type { Calendar } from './calendar-api'

const calendars: Calendar[] = [
  {
    id: 'personal',
    name: 'Personal',
    isDefault: true,
    myRights: {
      mayReadItems: true,
      mayWriteAll: true,
      mayWriteOwn: true,
      mayDelete: true,
      mayRSVP: true,
    },
  },
]
const content =
  'BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:sample@example.org\r\nSUMMARY:Пример\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n'

async function mount(
  available = calendars,
  onImport = vi.fn().mockResolvedValue(undefined),
  source: 'file' | 'attachment' = 'file',
) {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  const onClose = vi.fn()
  const onSettled = vi.fn()
  await act(async () =>
    root.render(
      <I18nProvider>
        {source === 'file' ? (
          <CalendarImportDialog
            source="file"
            calendars={available}
            defaultCalendar="personal"
            onImport={onImport}
            onClose={onClose}
            onSettled={onSettled}
          />
        ) : (
          <CalendarImportDialog
            source="attachment"
            attachmentName="invite.ics"
            calendars={available}
            defaultCalendar="personal"
            onImport={onImport}
            onClose={onClose}
            onSettled={onSettled}
          />
        )}
      </I18nProvider>,
    ),
  )
  return { root, onImport, onClose, onSettled }
}

async function chooseFile(bytes = new TextEncoder().encode(content), size = bytes.byteLength) {
  const file = new File([bytes], 'event.ics', { type: 'text/calendar' })
  const read = vi.fn().mockResolvedValue(bytes.buffer)
  Object.defineProperty(file, 'arrayBuffer', { value: read })
  Object.defineProperty(file, 'size', { value: size })
  const input = document.querySelector<HTMLInputElement>('#calendar-import-file')!
  Object.defineProperty(input, 'files', { value: [file], configurable: true })
  await act(async () => input.dispatchEvent(new Event('change', { bubbles: true })))
  return read
}

function submit() {
  return document.querySelector<HTMLButtonElement>('button[type="submit"]')!
}
async function confirm() {
  await act(async () =>
    document.querySelector<HTMLButtonElement>('#calendar-import-confirm')!.click(),
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn()
      unobserve = vi.fn()
      disconnect = vi.fn()
    },
  )
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
})
afterEach(() => {
  document.body.innerHTML = ''
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('CalendarImportDialog', () => {
  it('confirms an owned attachment without accepting a replacement local file', async () => {
    const view = await mount(calendars, vi.fn().mockResolvedValue(undefined), 'attachment')
    try {
      expect(document.querySelector('input[type="file"]')).toBeNull()
      expect(submit().disabled).toBe(true)
      await confirm()
      await act(async () => submit().click())
      expect(view.onImport).toHaveBeenCalledExactlyOnceWith('personal')
      expect(view.onSettled).toHaveBeenCalledTimes(1)
    } finally {
      await act(async () => view.root.unmount())
    }
  })

  it('invalidates the previous confirmation when a replacement file is chosen', async () => {
    const view = await mount()
    try {
      await chooseFile()
      await confirm()
      expect(submit().disabled).toBe(false)
      await chooseFile()
      expect(submit().disabled).toBe(true)
      expect(view.onImport).not.toHaveBeenCalled()
    } finally {
      await act(async () => view.root.unmount())
    }
  })
  it('requires explicit confirmation and sends the original UTF-8 contents only once', async () => {
    const view = await mount()
    try {
      await chooseFile()
      expect(submit().disabled).toBe(true)
      await act(async () => submit().click())
      expect(view.onImport).not.toHaveBeenCalled()
      await confirm()
      await act(async () => submit().click())
      expect(view.onImport).toHaveBeenCalledExactlyOnceWith('personal', content)
      expect(view.onSettled).toHaveBeenCalledTimes(1)
      expect(document.querySelector('[role="status"]')?.textContent).toBe('Import completed.')
      expect(submit().disabled).toBe(true)
    } finally {
      await act(async () => view.root.unmount())
    }
  })

  it('does not read a file or dispatch without a writable destination', async () => {
    const view = await mount([
      {
        ...calendars[0],
        myRights: { ...calendars[0].myRights, mayWriteAll: false, mayWriteOwn: false },
      },
    ])
    try {
      const read = await chooseFile()
      await confirm()
      await act(async () => submit().click())
      expect(submit().disabled).toBe(true)
      expect(read).not.toHaveBeenCalled()
      expect(view.onImport).not.toHaveBeenCalled()
    } finally {
      await act(async () => view.root.unmount())
    }
  })

  it('rejects excessive files before reading their contents', async () => {
    const view = await mount()
    try {
      const read = await chooseFile(undefined, 1024 * 1024 + 1)
      await confirm()
      await act(async () => submit().click())
      expect(read).not.toHaveBeenCalled()
      expect(view.onImport).not.toHaveBeenCalled()
      expect(document.querySelector('[role="alert"]')?.textContent).toContain('exceeds 1 MiB')
    } finally {
      await act(async () => view.root.unmount())
    }
  })

  it('does not silently replace invalid UTF-8 or mark a local decode failure dispatched', async () => {
    const view = await mount()
    try {
      await chooseFile(new Uint8Array([0xff]))
      await confirm()
      await act(async () => submit().click())
      expect(view.onImport).not.toHaveBeenCalled()
      expect(view.onSettled).not.toHaveBeenCalled()
      expect(document.querySelector('[role="alert"]')?.textContent).toContain('valid UTF-8')
      expect(submit().disabled).toBe(false)
    } finally {
      await act(async () => view.root.unmount())
    }
  })

  it('refreshes after an unknown outcome but never replays or reports success', async () => {
    const view = await mount(
      calendars,
      vi.fn().mockRejectedValue({ code: 'upstream.unavailable', message: 'private detail' }),
    )
    try {
      await chooseFile()
      await confirm()
      await act(async () => submit().click())
      expect(view.onSettled).toHaveBeenCalledTimes(1)
      expect(document.querySelector('[role="status"]')).toBeNull()
      expect(document.body.textContent).not.toContain('private detail')
      expect(submit().disabled).toBe(true)
      await act(async () => submit().click())
      expect(view.onImport).toHaveBeenCalledTimes(1)
    } finally {
      await act(async () => view.root.unmount())
    }
  })

  it('prevents dismissal and double submission while a mutation is pending', async () => {
    let finish!: () => void
    const view = await mount(
      calendars,
      vi.fn(
        () =>
          new Promise<void>((resolve) => {
            finish = resolve
          }),
      ),
    )
    try {
      await chooseFile()
      await confirm()
      await act(async () => submit().click())
      const close = Array.from(document.querySelectorAll('button')).find(
        (button) => button.textContent === 'Close',
      )!
      expect(close.disabled).toBe(true)
      await act(async () => {
        close.click()
        submit().click()
      })
      expect(view.onClose).not.toHaveBeenCalled()
      expect(view.onImport).toHaveBeenCalledTimes(1)
      await act(async () => finish())
      expect(view.onSettled).toHaveBeenCalledTimes(1)
    } finally {
      await act(async () => view.root.unmount())
    }
  })
})
