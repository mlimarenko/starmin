// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { I18nProvider } from '@/i18n/provider'
import type { BulkRunSummary } from '@/lib/bulk-runner'

import type { BulkTarget, DeleteSelectedState } from './mailbox-bulk-actions'
import { MailboxBulkActions } from './mailbox-bulk-actions'

const targets: BulkTarget[] = [
  { id: 'a', email: 'alice@example.com' },
  { id: 'b', email: 'bob@example.com' },
]

beforeEach(() => {
  // Pin the catalogue: without a browser the provider reads the ambient locale.
  vi.stubGlobal('localStorage', { getItem: () => 'en', setItem: () => {} })
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
})

afterEach(() => {
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

describe('MailboxBulkActions bulk delete', () => {
  it('requires the exact selected count before deleting the mailboxes', async () => {
    const onDelete = vi.fn()
    const deleteSelected: DeleteSelectedState = {
      pending: false,
      result: null,
      error: null,
      onDelete,
      onClearResult: () => {},
    }
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    try {
      await act(async () =>
        root.render(
          <I18nProvider>
            <MailboxBulkActions
              targets={targets}
              pending={false}
              result={null}
              error={null}
              onSubmit={() => {}}
              onClearResult={() => {}}
              onClearSelection={() => {}}
              deleteSelected={deleteSelected}
            />
          </I18nProvider>,
        ),
      )
      const open = [...container.querySelectorAll<HTMLButtonElement>('button')].find(
        (button) => button.textContent === 'Delete',
      )!
      await act(async () => open.click())
      const dialog = document.querySelector('[role="alertdialog"]')!
      expect(dialog.textContent).toContain('Type 2 to confirm the number of selected items')
      const confirm = [...dialog.querySelectorAll<HTMLButtonElement>('button')].find(
        (button) => button.textContent === 'Confirm',
      )!
      const input = dialog.querySelector('input')!
      expect(confirm.disabled).toBe(true)
      await act(async () => confirm.click())
      expect(onDelete).not.toHaveBeenCalled()
      const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!
      for (const value of ['1', '02', '2 ']) {
        await act(async () => {
          setValue.call(input, value)
          input.dispatchEvent(new Event('input', { bubbles: true }))
        })
        expect(confirm.disabled).toBe(true)
        expect(onDelete).not.toHaveBeenCalled()
      }
      await act(async () => {
        setValue.call(input, '2')
        input.dispatchEvent(new Event('input', { bubbles: true }))
      })
      expect(confirm.disabled).toBe(false)
      await act(async () => confirm.click())
      expect(onDelete).toHaveBeenCalledTimes(1)
      expect(onDelete).toHaveBeenCalledWith(targets)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('keeps a delete result visible without a selection and never shows the raw code', () => {
    const result: BulkRunSummary = {
      succeeded: 1,
      failed: 1,
      results: [
        { id: 'a', email: 'alice@example.com', outcome: 'ok' },
        { id: 'b', email: 'bob@example.com', outcome: 'error', code: 'stalwart.unavailable' },
      ],
      failedIds: ['b'],
      succeededIds: ['a'],
    }
    const html = renderToStaticMarkup(
      <I18nProvider>
        <MailboxBulkActions
          targets={[]}
          pending={false}
          result={null}
          error={null}
          onSubmit={() => {}}
          onClearResult={() => {}}
          onClearSelection={() => {}}
          deleteSelected={{
            pending: false,
            result,
            error: null,
            onDelete: () => {},
            onClearResult: () => {},
          }}
        />
      </I18nProvider>,
    )
    expect(html).toContain('1 completed')
    expect(html).toContain('The mail server is unavailable.')
    expect(html).not.toContain('stalwart.unavailable')
  })

  it('hides the delete action unless the destructive state is provided', () => {
    const html = renderToStaticMarkup(
      <I18nProvider>
        <MailboxBulkActions
          targets={targets}
          pending={false}
          result={null}
          error={null}
          onSubmit={() => {}}
          onClearResult={() => {}}
          onClearSelection={() => {}}
        />
      </I18nProvider>,
    )
    expect(html).not.toContain('>Delete<')
  })
})
