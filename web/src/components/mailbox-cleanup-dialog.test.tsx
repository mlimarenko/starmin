// @vitest-environment jsdom
import { act, useState } from 'react'
import type { ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { I18nProvider } from '@/i18n/provider'
import { findErrorMessage, translate } from '@/i18n'
import { MailboxCleanupDialog } from './mailbox-cleanup-dialog'

const api = vi.hoisted(() => ({
  preview: vi.fn(),
  execute: vi.fn(),
  folders: vi.fn(),
  messages: vi.fn(),
}))
vi.mock('@/api/queries', () => ({
  useFolders: (...args: unknown[]) => {
    api.folders(...args)
    return {
      data: [
        { id: 'inbox', name: 'Inbox', role: 'inbox' },
        { id: 'archive', name: 'Archive', role: null },
        { id: 'sent', name: 'Sent', role: 'sent' },
        { id: 'drafts', name: 'Drafts', role: 'drafts' },
        { id: 'trash', name: 'Trash', role: 'trash' },
      ],
      isLoading: false,
      isError: false,
    }
  },
  useMailboxCleanup: () => {
    const [pending, setPending] = useState(false)
    return {
      preview: {
        isPending: pending,
        mutateAsync: async (body: unknown) => {
          setPending(true)
          try {
            return await api.preview(body)
          } finally {
            setPending(false)
          }
        },
      },
      execute: {
        isPending: pending,
        mutateAsync: async (body: unknown) => {
          setPending(true)
          try {
            return await api.execute(body)
          } finally {
            setPending(false)
          }
        },
      },
    }
  },
  useMessages: api.messages,
}))

// Use native controls to exercise controlled mode/folder changes without Radix geometry.
vi.mock('@/components/ui/select', async () => {
  const { createContext, useContext } = await import('react')
  const Context = createContext<(value: string) => void>(() => {})
  return {
    Select: ({
      value,
      onValueChange,
      children,
    }: {
      value: string
      onValueChange: (value: string) => void
      children: ReactNode
    }) => (
      <Context.Provider value={onValueChange}>
        <div data-value={value}>{children}</div>
      </Context.Provider>
    ),
    SelectTrigger: ({ id }: { id: string }) => <span id={id} />,
    SelectValue: () => null,
    SelectContent: ({ children }: { children: ReactNode }) => <div>{children}</div>,
    SelectItem: ({ value, children }: { value: string; children: ReactNode }) => {
      const change = useContext(Context)
      return (
        <button type="button" onClick={() => change(value)}>
          {children}
        </button>
      )
    },
  }
})

let root: ReturnType<typeof createRoot>
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.setItem('starmin.lang', 'en')
  api.preview.mockReset()
  api.execute.mockReset()
  api.messages.mockClear()
})
afterEach(async () => {
  if (root) await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

async function mount(ids?: string[]) {
  const container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  await act(async () =>
    root.render(
      <I18nProvider>
        <MailboxCleanupDialog
          accountId="account"
          email="mailbox@example.com"
          open
          onClose={() => {}}
          initialSelection={ids ? { kind: 'selected', folder_id: 'inbox', ids } : undefined}
        />
      </I18nProvider>,
    ),
  )
}
function button(text: string) {
  const found = [...document.querySelectorAll('button')].find((item) => item.textContent === text)
  expect(found).toBeDefined()
  return found!
}
async function click(text: string) {
  await act(async () => button(text).click())
}
async function folder(name: string) {
  const checkbox = document.querySelector<HTMLButtonElement>(
    `[role="checkbox"][aria-label="${name}"]`,
  )
  expect(checkbox).not.toBeNull()
  await act(async () => checkbox!.click())
}
async function input(id: string, value: string) {
  const field = document.getElementById(id) as HTMLInputElement
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field, value)
    field.dispatchEvent(new Event('input', { bubbles: true }))
    field.dispatchEvent(new Event('change', { bubbles: true }))
  })
}
function preview(selection: unknown, action = 'move-to-trash', count = 2) {
  return {
    selection,
    action,
    count,
    bytes: 64,
    matched_total: 8,
    has_more: true,
    protected_count: 3,
    limit: 1000,
    fingerprint: 'snapshot',
  }
}

describe('MailboxCleanupDialog', () => {
  it('offers one-click UTC age filters and invalidates a previous preview', async () => {
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(new Date('2026-10-02T10:30:00Z'))
    try {
      api.preview.mockImplementation(async (selection) => preview(selection))
      await mount()
      await click('Older than 90 days')
      await click('Preview')
      expect(api.preview).toHaveBeenLastCalledWith({
        kind: 'older',
        folder_ids: ['inbox'],
        before: '2026-07-04T00:00:00Z',
      })
      expect(button('Move to trash')).toBeDefined()
      await click('Older than 180 days')
      expect(document.body.textContent).not.toContain('in this batch')
      expect(api.execute).not.toHaveBeenCalled()
    } finally {
      vi.useRealTimers()
    }
  })

  it('loads metadata only, excludes protected old-mail folders, and invalidates preview on date/folder/mode changes', async () => {
    api.preview.mockImplementation(async (selection) => preview(selection))
    await mount()
    expect(api.messages).not.toHaveBeenCalled()
    expect(document.querySelector('[role="checkbox"][aria-label="Drafts"]')).toBeNull()
    expect(
      [...document.querySelectorAll('button')].some((item) => item.textContent === 'Sent'),
    ).toBe(false)
    expect(button('Preview').disabled).toBe(true)
    await input('cleanup-date', '2026-09-01')
    await click('Preview')
    expect(api.preview).toHaveBeenLastCalledWith({
      kind: 'older',
      folder_ids: ['inbox'],
      before: '2026-09-01T00:00:00Z',
    })
    expect(button('Move to trash')).toBeDefined()
    await input('cleanup-date', '2026-08-01')
    expect(document.body.textContent).not.toContain('in this batch')
    await click('Preview')
    await folder('Archive')
    expect(document.body.textContent).not.toContain('in this batch')
    await click('Preview')
    await click('Empty trash')
    expect(document.body.textContent).not.toContain('in this batch')
    expect(api.execute).not.toHaveBeenCalled()
  })

  it('previews all eligible folders once and executes the exact returned scope', async () => {
    api.preview.mockImplementation(async (selection) => preview(selection))
    api.execute.mockResolvedValue({
      action: 'move-to-trash',
      succeeded_ids: ['shared'],
      failed: [],
      not_attempted_ids: [],
    })
    await mount()
    await input('cleanup-date', '2026-09-01')
    await folder('All eligible folders')
    await click('Preview')
    const selection = {
      kind: 'older',
      folder_ids: ['archive', 'inbox'],
      before: '2026-09-01T00:00:00Z',
    }
    expect(api.preview).toHaveBeenCalledExactlyOnceWith(selection)
    await click('Move to trash')
    expect(api.execute).toHaveBeenCalledExactlyOnceWith({ selection, fingerprint: 'snapshot' })
    expect(document.body.textContent).toContain('Succeeded: 1')
  })

  it('invalidates preview when any folder changes and blocks an empty source list', async () => {
    api.preview.mockImplementation(async (selection) => preview(selection))
    await mount()
    await input('cleanup-date', '2026-09-01')
    await folder('Archive')
    await click('Preview')
    expect(api.preview.mock.calls[0][0].folder_ids).toEqual(['archive', 'inbox'])
    await folder('Inbox')
    expect(document.body.textContent).not.toContain('in this batch')
    await click('Preview')
    expect(api.preview.mock.calls[1][0].folder_ids).toEqual(['archive'])
    await folder('Archive')
    expect(button('Preview').disabled).toBe(true)
    expect(api.execute).not.toHaveBeenCalled()
  })

  it('requires preview and exact email before irreversible deletion', async () => {
    api.preview.mockImplementation(async (selection) => preview(selection, 'delete-permanently'))
    api.execute.mockResolvedValue({
      action: 'delete-permanently',
      succeeded_ids: ['one'],
      failed: [],
      not_attempted_ids: [],
    })
    await mount()
    await click('Empty trash')
    expect(document.body.textContent).not.toContain('Type mailbox@example.com')
    await click('Preview')
    expect(button('Permanently delete').disabled).toBe(true)
    await input('cleanup-confirm', 'wrong@example.com')
    expect(button('Permanently delete').disabled).toBe(true)
    await input('cleanup-confirm', 'mailbox@example.com')
    await click('Permanently delete')
    expect(api.execute).toHaveBeenCalledTimes(1)
    expect(api.execute).toHaveBeenCalledWith({
      selection: { kind: 'trash' },
      fingerprint: 'snapshot',
    })
    expect(document.body.textContent).toContain('Succeeded: 1')
  })

  it('blocks empty selections and zero-count previews', async () => {
    await mount([])
    expect(button('Preview').disabled).toBe(true)
    await act(async () => root.unmount())
    api.preview.mockImplementation(async (selection) => preview(selection, 'move-to-trash', 0))
    await mount(['one'])
    await click('Preview')
    expect(button('Move to trash').disabled).toBe(true)
    expect(api.execute).not.toHaveBeenCalled()
  })

  it('prevents duplicate mutations, reports actual partial counts and never retries', async () => {
    api.preview.mockImplementation(async (selection) => preview(selection))
    let resolve!: (value: unknown) => void
    api.execute.mockImplementation(
      () =>
        new Promise((done) => {
          resolve = done
        }),
    )
    await mount(['one', 'two'])
    await click('Preview')
    await act(async () => {
      const action = button('Move to trash')
      action.click()
      action.click()
    })
    expect(api.execute).toHaveBeenCalledTimes(1)
    await act(async () =>
      resolve({
        action: 'move-to-trash',
        succeeded_ids: ['one'],
        failed: [{ id: 'two', code: 'mail.cleanup_failed' }],
        not_attempted_ids: ['three'],
      }),
    )
    expect(document.body.textContent).toContain('Succeeded: 1 · Failed: 1 · Not attempted: 1')
    expect(document.body.textContent).toContain('Do not automatically repeat')
    expect(document.body.textContent).not.toContain('freed')
    expect(api.execute).toHaveBeenCalledTimes(1)
  })

  it('invalidates a failed execution, hides raw errors and requires new preparation', async () => {
    api.preview.mockImplementation(async (selection) => preview(selection))
    api.execute.mockRejectedValue({ code: 'mail.cleanup_changed', message: 'raw server details' })
    await mount(['one'])
    await click('Preview')
    await click('Move to trash')
    expect(document.body.textContent).toContain('Mail changed since preview')
    expect(document.body.textContent).not.toContain('raw server details')
    expect(button('Preview')).toBeDefined()
    expect(api.execute).toHaveBeenCalledTimes(1)
    await click('Preview')
    expect(api.preview).toHaveBeenCalledTimes(2)
  })

  it('translates the capability and every cleanup error in both languages', () => {
    for (const lang of ['en', 'ru'] as const) {
      expect(translate(lang, 'tokens.capabilities.manage-mail')).not.toContain(
        'tokens.capabilities',
      )
      for (const code of [
        'mail.cleanup_invalid',
        'mail.cleanup_changed',
        'mail.trash_unavailable',
        'mail.cleanup_failed',
        'mail.cleanup_unknown',
      ])
        expect(findErrorMessage(lang, code)).toBeTruthy()
    }
  })
})
