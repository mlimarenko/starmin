// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import type { SpamField } from '@/lib/spam-editor'

import { SpamEditorForm } from './spam-editor-form'
import { SpamExpressionEditor } from './spam-expression-editor'
import { SpamDeleteButton } from './spam-entry-controls'

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

beforeEach(() => {
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
})
afterEach(() => {
  vi.unstubAllGlobals()
  document.body.replaceChildren()
  localStorage.clear()
})

async function mount(element: React.ReactNode) {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  const render = async (value: React.ReactNode) =>
    act(async () => root.render(<I18nProvider>{value}</I18nProvider>))
  await render(element)
  return { container, render, cleanup: () => act(async () => root.unmount()) }
}
async function input(element: HTMLInputElement, value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(element, value)
    element.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('typed spam editor forms', () => {
  const fields = [
    { key: 'host', label: 'spam.pyzor.host', control: 'text' },
    { key: 'port', label: 'spam.pyzor.port', control: 'number', min: 1, max: 65535, integer: true },
  ] as const satisfies readonly SpamField<{ host: string; port: number }>[]

  it('rebases untouched fields on refresh, submits only dirty fields and preserves a rejected draft', async () => {
    const save = vi
      .fn()
      .mockRejectedValue({ code: 'stalwart.unavailable', message: 'private upstream detail' })
    const view = await mount(
      <SpamEditorForm
        values={{ host: 'pyzor.example.com', port: 24441 }}
        fields={fields}
        onSave={save}
      />,
    )
    try {
      await input(view.container.querySelector('input')!, 'custom.example.com')
      await view.render(
        <SpamEditorForm
          values={{ host: 'fresh.example.com', port: 24442 }}
          fields={fields}
          onSave={save}
        />,
      )
      expect([...view.container.querySelectorAll('input')].map((field) => field.value)).toEqual([
        'custom.example.com',
        '24442',
      ])
      await act(async () =>
        view.container.querySelector<HTMLButtonElement>('button[type="submit"]')!.click(),
      )
      expect(save).toHaveBeenCalledWith(
        { host: 'custom.example.com' },
        { host: 'custom.example.com', port: 24442 },
      )
      expect(view.container.querySelector('input')!.value).toBe('custom.example.com')
      expect(view.container.querySelector('[role="alert"]')).not.toBeNull()
      expect(view.container.textContent).not.toContain('private upstream detail')
    } finally {
      await view.cleanup()
    }
  })

  it('does not clear or resend a draft while saving', async () => {
    let finish!: () => void
    const save = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve
        }),
    )
    const view = await mount(
      <SpamEditorForm
        values={{ host: 'pyzor.example.com', port: 24441 }}
        fields={fields}
        onSave={save}
      />,
    )
    try {
      await input(view.container.querySelector('input')!, 'custom.example.com')
      const submit = view.container.querySelector<HTMLButtonElement>('button[type="submit"]')!
      await act(async () => submit.click())
      expect(submit.disabled).toBe(true)
      expect(view.container.querySelector('input')!.disabled).toBe(true)
      await act(async () => submit.click())
      expect(save).toHaveBeenCalledTimes(1)
      await act(async () => finish())
    } finally {
      await view.cleanup()
    }
  })

  it('keeps expression branches ordered and exposes labeled reorder controls', async () => {
    const expression = {
      branches: [
        { condition: 'score > 5', value: "'HIGH'" },
        { condition: 'score > 1', value: "'LOW'" },
      ],
      otherwise: 'false',
    }
    const change = vi.fn()
    const view = await mount(
      <SpamExpressionEditor value={expression} onChange={change} label="Condition" />,
    )
    try {
      expect(view.container.querySelectorAll('textarea')).toHaveLength(5)
      expect(view.container.querySelector('label')!.htmlFor).toBe(
        view.container.querySelector('textarea')!.id,
      )
      await act(async () =>
        view.container
          .querySelector<HTMLButtonElement>('button[aria-label="Move branch 2 up"]')!
          .click(),
      )
      expect(change).toHaveBeenCalledWith({
        branches: [expression.branches[1], expression.branches[0]],
        otherwise: 'false',
      })
    } finally {
      await view.cleanup()
    }
  })

  it('requires an exact entry name and keeps a failed deletion open', async () => {
    const remove = vi.fn().mockRejectedValue({ code: 'stalwart.unavailable' })
    const view = await mount(<SpamDeleteButton name="EXAMPLE" onDelete={remove} />)
    try {
      await act(async () => view.container.querySelector('button')!.click())
      const dialog = document.querySelector('[role="alertdialog"]')!
      const confirm = dialog.querySelector<HTMLButtonElement>('button[type="submit"]')!
      expect(confirm.disabled).toBe(true)
      await input(dialog.querySelector('input')!, 'example')
      expect(confirm.disabled).toBe(true)
      await input(dialog.querySelector('input')!, 'EXAMPLE')
      await act(async () => confirm.click())
      expect(remove).toHaveBeenCalledTimes(1)
      expect(document.querySelector('[role="alertdialog"] [role="alert"]')).not.toBeNull()
    } finally {
      await view.cleanup()
    }
  })
})
