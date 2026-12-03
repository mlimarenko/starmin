// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { I18nProvider } from '@/i18n/provider'
import { TableBulkActions } from './table-bulk-actions'

beforeEach(() => {
  vi.stubGlobal('localStorage', { getItem: () => 'en', setItem: () => {} })
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
})

afterEach(() => {
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

describe('TableBulkActions', () => {
  it('requires the exact total count before deleting a large immutable selection', async () => {
    const execute = vi.fn()
    const targets = Array.from({ length: 1091 }, (_, index) => ({ id: `id-${index}` }))
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    try {
      await act(async () =>
        root.render(
          <I18nProvider>
            <TableBulkActions
              targets={targets}
              actions={[
                {
                  id: 'delete',
                  label: 'Delete',
                  variant: 'destructive',
                  confirmTitle: (count) => `Delete ${count} items?`,
                  onExecute: execute,
                },
              ]}
              pending={false}
              result={null}
              error={null}
              onClearResult={() => {}}
              onClearSelection={() => {}}
            />
          </I18nProvider>,
        ),
      )
      const open = [...container.querySelectorAll<HTMLButtonElement>('button')].find(
        (button) => button.textContent === 'Delete',
      )!
      await act(async () => open.click())
      const dialog = document.querySelector('[role="alertdialog"]')!
      expect(dialog.textContent).toContain('Type 1091 to confirm the number of selected items')
      const confirm = [...dialog.querySelectorAll<HTMLButtonElement>('button')].find(
        (button) => button.textContent === 'Confirm',
      )!
      const input = dialog.querySelector('input')!
      expect(confirm.disabled).toBe(true)
      await act(async () => confirm.click())
      expect(execute).not.toHaveBeenCalled()
      const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!
      for (const value of ['100', '1090', '01091', '1091 ']) {
        await act(async () => {
          setValue.call(input, value)
          input.dispatchEvent(new Event('input', { bubbles: true }))
        })
        expect(confirm.disabled).toBe(true)
        expect(execute).not.toHaveBeenCalled()
      }
      await act(async () => {
        setValue.call(input, '1091')
        input.dispatchEvent(new Event('input', { bubbles: true }))
      })
      expect(confirm.disabled).toBe(false)
      await act(async () => confirm.click())
      expect(execute).toHaveBeenCalledTimes(1)
      expect(execute).toHaveBeenCalledWith(targets)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('dismisses an open confirmation when its selected targets change', async () => {
    const execute = vi.fn()
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    const render = async (label: string) =>
      act(async () =>
        root.render(
          <I18nProvider>
            <TableBulkActions
              targets={[{ id: 'a', label }]}
              actions={[
                {
                  id: 'delete',
                  label: 'Delete',
                  confirmTitle: () => 'Delete selected rows?',
                  onExecute: execute,
                },
              ]}
              pending={false}
              result={null}
              error={null}
              onClearResult={() => {}}
              onClearSelection={() => {}}
            />
          </I18nProvider>,
        ),
      )
    try {
      await render('first@example.com')
      const deleteButton = [...container.querySelectorAll<HTMLButtonElement>('button')].find(
        (e) => e.textContent === 'Delete',
      )!
      await act(async () => deleteButton.click())
      expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain(
        'first@example.com',
      )
      await render('changed@example.com')
      expect(document.querySelector('[role="alertdialog"]')).toBeNull()
      expect(execute).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('renders nothing when targets are empty and no result/error', () => {
    const html = renderToStaticMarkup(
      <I18nProvider>
        <TableBulkActions
          targets={[]}
          actions={[]}
          pending={false}
          result={null}
          error={null}
          onClearResult={() => {}}
          onClearSelection={() => {}}
        />
      </I18nProvider>,
    )
    expect(html).toBe('')
  })

  it('renders a named group with target count, scope hint and actions', () => {
    const targets = [
      { id: '1', label: 'Item 1' },
      { id: '2', label: 'Item 2' },
    ]
    const actions = [
      {
        id: 'delete',
        label: 'Delete items',
        confirmTitle: (n: number) => `Delete ${n} items`,
        onExecute: vi.fn(),
      },
    ]

    const html = renderToStaticMarkup(
      <I18nProvider>
        <TableBulkActions
          targets={targets}
          actions={actions}
          pending={false}
          result={null}
          error={null}
          onClearResult={() => {}}
          onClearSelection={() => {}}
          scopeHint="current page only"
          onExportCsv={() => {}}
          exportLabel="Export selected CSV"
        />
      </I18nProvider>,
    )

    expect(html).toContain('role="group" aria-label="Actions"')
    expect(html).toContain('2 selected')
    expect(html).toContain('(current page only)')
    expect(html).toContain('Delete items')
    expect(html).toContain('Export selected CSV')
  })

  it('renders result summary with succeeded and failed items', () => {
    const html = renderToStaticMarkup(
      <I18nProvider>
        <TableBulkActions
          targets={[]}
          actions={[]}
          pending={false}
          result={{
            succeeded: 1,
            failed: 1,
            results: [
              { id: '1', outcome: 'ok' },
              { id: '2', outcome: 'error', code: 'address.taken' },
            ],
            succeededIds: ['1'],
            failedIds: ['2'],
          }}
          error={null}
          onClearResult={() => {}}
          onClearSelection={() => {}}
        />
      </I18nProvider>,
    )

    expect(html).toContain('1 completed')
    expect(html).toContain('Done')
    expect(html).not.toContain('Updated')
    expect(html).toContain('1 failed')
    expect(html).toContain('Dismiss')
  })
})
