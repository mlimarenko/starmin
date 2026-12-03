// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  defaultScheduler,
  notifyManager,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { ApiError } from '@/api/client'
import type { ListAdmissionView } from '@/api/endpoints'
import { queryKeys } from '@/api/queries'
import { ListAdmission } from '@/components/list-admission'
import { LANGUAGE_STORAGE_KEY, translate } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'

const api = vi.hoisted(() => ({ listAdmission: vi.fn(), setListAdmission: vi.fn() }))
const toast = vi.hoisted(() => ({ success: vi.fn(), warning: vi.fn() }))
vi.mock('sonner', () => ({ toast }))
vi.mock('@/api/endpoints', async (original) => ({
  ...(await original<typeof import('@/api/endpoints')>()),
  ...api,
}))

const initial: ListAdmissionView = {
  policy: { mode: 'authenticated', allow: ['sender@example.com'], deny: [] },
  revision: 'original-revision',
  configured: true,
  inherited_from: [],
}

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  api.listAdmission.mockReset().mockResolvedValue(initial)
  api.setListAdmission.mockReset()
  toast.success.mockReset()
  toast.warning.mockReset()
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
})

afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

async function mount(canEdit = true) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider>
          <ListAdmission id="list-id" canEdit={canEdit} />
        </I18nProvider>
      </QueryClientProvider>,
    )
  })
  return {
    client,
    container,
    cleanup: async () => {
      await act(async () => root.unmount())
      client.clear()
    },
  }
}

function button(label: string, within: ParentNode = document) {
  const found = [...within.querySelectorAll<HTMLButtonElement>('button')].find(
    (item) => item.textContent?.trim() === label,
  )
  if (!found) throw new Error(`Missing button: ${label}`)
  return found
}

async function enter(id: string, value: string) {
  const field = document.getElementById(id) as HTMLTextAreaElement
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(field, value)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

async function confirmSave(language: 'en' | 'ru' = 'en') {
  const label = translate(language, 'lists.admission.save')
  await act(async () => button(label).click())
  const dialog = document.querySelector('[role="alertdialog"]')!
  expect(api.setListAdmission).not.toHaveBeenCalled()
  await act(async () => button(label, dialog).click())
}

describe('mailing-list sender admission', () => {
  it('shows acknowledged reload warnings without reporting a failed save', async () => {
    const view = await mount()
    try {
      const saved = {
        ...initial,
        policy: { ...initial.policy, allow: ['edited@example.com'] },
        revision: 'saved-revision',
        reload_warning_count: 2,
      }
      api.setListAdmission.mockResolvedValue(saved)
      api.listAdmission.mockResolvedValue(saved)
      await enter('list-admission-allow', 'edited@example.com')
      await confirmSave()
      expect(toast.warning).toHaveBeenCalledExactlyOnceWith(
        translate('en', 'lists.admission.savedWarning', { count: 2 }),
      )
      expect(toast.success).not.toHaveBeenCalled()
      expect(document.querySelector('[role="alert"]')).toBeNull()
      expect(view.container.querySelector('[role="status"]')?.textContent).toContain('2')
      expect(button('Save and apply').disabled).toBe(true)
    } finally {
      await view.cleanup()
    }
  })
  it('requires confirmation, keeps the captured revision and blocks duplicate saves', async () => {
    let finish!: (value: ListAdmissionView) => void
    api.setListAdmission.mockImplementation(
      () =>
        new Promise((resolve) => {
          finish = resolve
        }),
    )
    const view = await mount()
    try {
      await enter('list-admission-allow', 'sender@example.com\n*@example.org')
      await enter('list-admission-deny', 'blocked@example.org')
      // A background read must not silently rebase an unsaved policy over another edit.
      await act(async () => {
        view.client.setQueryData(queryKeys.listAdmission('list-id'), {
          ...initial,
          revision: 'another-administrator',
        })
      })
      await confirmSave()
      expect(api.setListAdmission).toHaveBeenCalledExactlyOnceWith('list-id', {
        revision: 'original-revision',
        confirm: true,
        policy: {
          mode: 'authenticated',
          allow: ['sender@example.com', '*@example.org'],
          deny: ['blocked@example.org'],
        },
      })
      expect(
        (document.getElementById('list-admission-allow') as HTMLTextAreaElement).readOnly,
      ).toBe(true)
      await act(async () => {
        view.container
          .querySelector('form')!
          .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
      })
      expect(api.setListAdmission).toHaveBeenCalledTimes(1)
      const saved = {
        ...initial,
        policy: {
          mode: 'authenticated' as const,
          allow: ['sender@example.com', '*@example.org'],
          deny: ['blocked@example.org'],
        },
        revision: 'saved-revision',
      }
      api.listAdmission.mockResolvedValue(saved)
      await act(async () => finish(saved))
      expect(button('Save and apply').disabled).toBe(true)
      expect(toast.success).toHaveBeenCalledTimes(1)
    } finally {
      await view.cleanup()
    }
  })

  it.each(['en', 'ru'] as const)(
    'preserves a failed draft and confirms discarding it (%s)',
    async (language) => {
      localStorage.setItem(LANGUAGE_STORAGE_KEY, language)
      api.setListAdmission.mockRejectedValue(
        new ApiError(503, 'stalwart.unavailable', 'RAW_UPSTREAM_SENTINEL'),
      )
      const view = await mount()
      try {
        await enter('list-admission-allow', 'edited@example.com')
        await confirmSave(language)
        expect(api.setListAdmission).toHaveBeenCalledTimes(1)
        expect((document.getElementById('list-admission-allow') as HTMLTextAreaElement).value).toBe(
          'edited@example.com',
        )
        expect(document.querySelector('[role="alert"]')).not.toBeNull()
        expect(document.body.textContent).not.toContain('RAW_UPSTREAM_SENTINEL')
        expect(toast.success).not.toHaveBeenCalled()
        const refresh = translate(language, 'common.refresh')
        await act(async () => button(refresh).click())
        const dialog = document.querySelector('[role="alertdialog"]')!
        expect(dialog).not.toBeNull()
        await act(async () => button(refresh, dialog).click())
        expect((document.getElementById('list-admission-allow') as HTMLTextAreaElement).value).toBe(
          'sender@example.com',
        )
      } finally {
        await view.cleanup()
      }
    },
  )

  it('shows the rule without write controls to readers', async () => {
    const view = await mount(false)
    try {
      expect(
        (document.getElementById('list-admission-allow') as HTMLTextAreaElement).readOnly,
      ).toBe(true)
      expect(document.querySelector('button[type="submit"]')).toBeNull()
      expect((document.getElementById('list-admission-mode') as HTMLButtonElement).disabled).toBe(
        true,
      )
      await act(async () =>
        view.container
          .querySelector('form')!
          .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
      )
      expect(api.setListAdmission).not.toHaveBeenCalled()
    } finally {
      await view.cleanup()
    }
  })
})
