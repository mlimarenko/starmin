// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { ApiError } from '@/api/client'
import type { TokenList } from '@/api/endpoints'
import { TokenCreateDialog } from '@/components/token-create-dialog'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'

const create = vi.hoisted(() => vi.fn())
vi.mock('@/api/endpoints', () => ({ createApiToken: create }))

const capabilities: TokenList['capabilities'] = [
  { id: 'view-directory', available: true },
  { id: 'read-mail', available: false },
  { id: 'manage-users', available: false },
]

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  create.mockReset().mockResolvedValue({
    item: { id: 1, name: 'Agent', capabilities: ['view-directory'] },
    secret: 'test-secret-not-a-real-token',
  })
})

afterEach(() => {
  document.body.innerHTML = ''
  localStorage.clear()
  vi.unstubAllGlobals()
})

async function mount(initial = capabilities) {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  const onClose = vi.fn()
  const onCreated = vi.fn()
  const render = async (items: TokenList['capabilities']) => {
    await act(async () =>
      root.render(
        <I18nProvider>
          <TokenCreateDialog capabilities={items} onClose={onClose} onCreated={onCreated} />
        </I18nProvider>,
      ),
    )
  }
  await render(initial)
  return {
    render,
    onClose,
    onCreated,
    cleanup: async () => {
      await act(async () => root.unmount())
    },
  }
}

function button(text: string) {
  const element = [...document.querySelectorAll<HTMLButtonElement>('button')].find(
    (item) => item.textContent?.trim() === text,
  )
  if (!element) throw new Error(`Missing button: ${text}`)
  return element
}

async function fillName() {
  await act(async () => {
    const input = document.querySelector<HTMLInputElement>('#token-name')!
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
      input,
      ' Agent ',
    )
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('token permission selection', () => {
  it.each(['en', 'ru'])(
    'shows forbidden permissions disabled and translated (%s)',
    async (language) => {
      localStorage.setItem(LANGUAGE_STORAGE_KEY, language)
      const view = await mount()
      try {
        expect(
          document.querySelector('#token-scope-view-directory')?.hasAttribute('disabled'),
        ).toBe(false)
        expect(document.querySelector('#token-scope-read-mail')?.hasAttribute('disabled')).toBe(
          true,
        )
        expect(document.querySelector('#token-scope-manage-users')?.hasAttribute('disabled')).toBe(
          true,
        )
        expect(document.querySelectorAll('[role="checkbox"][data-state="checked"]')).toHaveLength(0)
        expect(document.body.textContent).toContain(
          language === 'en' ? 'Unavailable to your role' : 'Недоступно вашей роли',
        )
        expect(document.body.textContent).not.toContain('tokens.capabilities.')
        expect(document.querySelector('#token-expiry')?.textContent).toContain(
          language === 'en' ? '30 days' : '30 дней',
        )
      } finally {
        await view.cleanup()
      }
    },
  )

  it('selects only current available permissions and requires an explicit selection', async () => {
    const view = await mount()
    try {
      await fillName()
      expect(button('Create token').disabled).toBe(true)
      await act(async () => button('Select all available').click())
      expect(document.querySelectorAll('[role="checkbox"][data-state="checked"]')).toHaveLength(1)
      await act(async () => button('Create token').click())
      expect(create).toHaveBeenCalledExactlyOnceWith({
        name: 'Agent',
        capabilities: ['view-directory'],
        expires_at: expect.any(String),
      })
      const expiry = Date.parse(create.mock.calls[0][0].expires_at)
      expect(expiry - Date.now()).toBeGreaterThan(29 * 86_400_000)
      expect(expiry - Date.now()).toBeLessThanOrEqual(30 * 86_400_000)
      expect(view.onCreated).toHaveBeenCalledOnce()
      expect(JSON.stringify(localStorage)).not.toContain('test-secret-not-a-real-token')
      expect(document.body.textContent).not.toContain('test-secret-not-a-real-token')
    } finally {
      await view.cleanup()
    }
  })

  it('makes every permission selectable when the backend declares it available', async () => {
    const view = await mount(capabilities.map((item) => ({ ...item, available: true })))
    try {
      expect(document.querySelectorAll('[role="checkbox"][disabled]')).toHaveLength(0)
      await fillName()
      await act(async () => button('Select all available').click())
      await act(async () => button('Create token').click())
      expect(create.mock.calls[0][0].capabilities).toEqual(capabilities.map((item) => item.id))
    } finally {
      await view.cleanup()
    }
  })

  it('removes a selected permission from submission after access is revoked', async () => {
    const view = await mount(capabilities.map((item) => ({ ...item, available: true })))
    try {
      await fillName()
      await act(async () => button('Select all available').click())
      await view.render(capabilities)
      expect(document.querySelector('#token-scope-read-mail')?.getAttribute('aria-checked')).toBe(
        'false',
      )
      await act(async () => button('Create token').click())
      expect(create.mock.calls[0][0].capabilities).toEqual(['view-directory'])
    } finally {
      await view.cleanup()
    }
  })

  it('keeps server permission rejection visible without showing raw errors or a secret', async () => {
    create.mockRejectedValue(new ApiError(403, 'tokens.scope_denied', 'private upstream text'))
    const view = await mount()
    try {
      await fillName()
      await act(async () => button('Select all available').click())
      await act(async () => button('Create token').click())
      expect(document.querySelector('[role="alert"]')?.textContent).toContain('no longer available')
      expect(document.body.textContent).not.toContain('private upstream text')
      expect(view.onCreated).not.toHaveBeenCalled()
      expect(button('Create token').disabled).toBe(false)
    } finally {
      await view.cleanup()
    }
  })
})
