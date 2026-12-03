// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { I18nProvider } from '@/i18n/provider'

import { MailboxRules } from './mailbox-rules'

const { saveRules } = vi.hoisted(() => ({ saveRules: vi.fn() }))

vi.mock('@/api/queries', () => ({
  queryKeys: { rules: (id: string) => ['accounts', id, 'rules'] },
  useRules: (id: string) => ({
    isLoading: false,
    isError: false,
    data: {
      default_utc_offset: id === 'alternate' ? '-0530' : '+0300',
      managed: id !== 'foreign',
      script: id === 'foreign' ? 'require ["fileinto"]; keep;' : null,
      other_active_script: id === 'foreign' ? 'Custom' : null,
      rules:
        id === 'foreign'
          ? null
          : id === 'a'
            ? {
                keep_copy: false,
                blocked_attachment_extensions: ['exe'],
                quarantine_spam: true,
                forward_to: ['first@example.com'],
                forward_window: {
                  start_date: '2026-10-01',
                  end_date: '2026-10-31',
                  utc_offset: '+0000',
                },
                auto_reply: null,
              }
            : {
                keep_copy: true,
                blocked_attachment_extensions: [],
                forward_to: ['second@example.com'],
                forward_window: null,
                auto_reply: null,
              },
    },
  }),
  useRulesMutations: () => ({
    save: { isPending: false, isError: false, mutate: saveRules },
    remove: { isPending: false, mutate: vi.fn() },
  }),
}))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  saveRules.mockClear()
})

afterEach(() => {
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

function mountRules() {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  const client = new QueryClient()

  const render = async (id: string, canManage = true) => {
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <I18nProvider>
            <MailboxRules accountId={id} email={`${id}@example.com`} canManage={canManage} />
          </I18nProvider>
        </QueryClientProvider>,
      )
    })
  }

  return {
    container,
    render,
    cleanup: async () => {
      await act(async () => root.unmount())
      client.clear()
    },
  }
}

async function submitExtensions(container: HTMLElement, value: string) {
  const field = container.querySelector<HTMLTextAreaElement>('#blocked-attachment-extensions')!
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(field, value)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
  const save = [...container.querySelectorAll('button')].find((button) =>
    /^(Save|Сохранить)$/.test(button.textContent?.trim() ?? ''),
  )!
  await act(async () => save.click())
}

describe('MailboxRules', () => {
  it.each(['b', 'alternate'])('uses the server default for new periods in %s', async (id) => {
    const { container, render, cleanup } = mountRules()
    try {
      await render(id)
      await act(async () => {
        container.querySelector<HTMLButtonElement>('#schedule-forward')!.click()
        container.querySelector<HTMLButtonElement>('#auto-reply')!.click()
      })
      const offset = id === 'alternate' ? '-0530' : '+0300'
      expect(container.querySelector('#forward-offset')).toBeNull()
      expect(container.querySelector('#auto-offset')).toBeNull()
      expect(container.textContent).toContain(id === 'alternate' ? 'GMT-05:30' : 'GMT+03:00')
      const start = container.querySelector<HTMLInputElement>('#forward-start')!
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
          start,
          '2026-10-05',
        )
        start.dispatchEvent(new Event('input', { bubbles: true }))
      })
      await submitExtensions(container, '')
      expect(saveRules).toHaveBeenCalledWith(
        expect.objectContaining({
          body: expect.objectContaining({
            forward_window: expect.objectContaining({ utc_offset: offset }),
            auto_reply: expect.objectContaining({ utc_offset: offset }),
          }),
        }),
        expect.anything(),
      )
    } finally {
      await cleanup()
    }
  })

  it('allows a read-only grant to expand the foreign policy script', async () => {
    const { container, render, cleanup } = mountRules()
    try {
      await render('foreign', false)
      const trigger = container.querySelector<HTMLButtonElement>('button[aria-expanded]')!
      expect(trigger.matches(':disabled')).toBe(false)
      await act(async () => trigger.click())
      expect(container.querySelector('pre')?.textContent).toContain('require ["fileinto"]; keep;')
      expect(container.querySelector('#blocked-attachment-extensions')?.matches(':disabled')).toBe(
        true,
      )
    } finally {
      await cleanup()
    }
  })
  it('shows existing rules without allowing a read-only grant to save', async () => {
    const { container, render, cleanup } = mountRules()
    try {
      await render('a', false)
      expect(container.textContent).toContain('first@example.com')
      const field = container.querySelector<HTMLTextAreaElement>('#blocked-attachment-extensions')!
      expect(field.matches(':disabled')).toBe(true)
      const save = [...container.querySelectorAll<HTMLButtonElement>('button')].find((button) =>
        /^(Save|Сохранить)$/.test(button.textContent?.trim() ?? ''),
      )!
      expect(save.matches(':disabled')).toBe(true)
      await act(async () => save.click())
      expect(saveRules).not.toHaveBeenCalled()
    } finally {
      await cleanup()
    }
  })
  it('does not carry delivery rules into another mailbox on a param-only navigation', async () => {
    const { container, render, cleanup } = mountRules()
    try {
      await render('a')
      expect(container.textContent).toContain('first@example.com')
      expect(container.querySelector('#forward-start')).not.toBeNull()
      expect(
        container.querySelector<HTMLTextAreaElement>('#blocked-attachment-extensions')!.value,
      ).toBe('exe')
      expect(container.querySelector('#quarantine-spam')!.getAttribute('aria-checked')).toBe('true')

      await render('b')
      expect(container.textContent).toContain('second@example.com')
      expect(container.textContent).not.toContain('first@example.com')
      expect(container.querySelector('#forward-start')).toBeNull()
      expect(
        container.querySelector<HTMLTextAreaElement>('#blocked-attachment-extensions')!.value,
      ).toBe('')
      expect(container.querySelector('#quarantine-spam')!.getAttribute('aria-checked')).toBe(
        'false',
      )
    } finally {
      await cleanup()
    }
  })

  it('submits attachment extensions while preserving the existing forwarding window', async () => {
    const { container, render, cleanup } = mountRules()
    try {
      await render('a')
      await submitExtensions(container, 'BAT, EXE; exe')
      expect(container.textContent).toContain('GMT+00:00')
      expect(container.querySelector('#forward-offset')).toBeNull()
      expect(saveRules).toHaveBeenCalledWith(
        {
          replaceActive: false,
          body: {
            keep_copy: false,
            forward_to: ['first@example.com'],
            blocked_attachment_extensions: ['BAT', 'EXE', 'exe'],
            quarantine_spam: true,
            condition: null,
            forward_window: {
              start_date: '2026-10-01',
              end_date: '2026-10-31',
              utc_offset: '+0000',
            },
            auto_reply: null,
          },
        },
        expect.objectContaining({ onSuccess: expect.any(Function) }),
      )
    } finally {
      await cleanup()
    }
  })

  it('allows clearing an existing attachment filter', async () => {
    const { container, render, cleanup } = mountRules()
    try {
      await render('a')
      await submitExtensions(container, '')
      expect(saveRules).toHaveBeenCalledWith(
        expect.objectContaining({
          body: expect.objectContaining({ blocked_attachment_extensions: [] }),
        }),
        expect.any(Object),
      )
    } finally {
      await cleanup()
    }
  })

  it('submits a sender, domain and subject condition when enabled', async () => {
    const { container, render, cleanup } = mountRules()
    try {
      await render('b')
      const toggle = container.querySelector<HTMLButtonElement>('#condition-enabled')!
      expect(toggle.getAttribute('aria-checked')).toBe('false')
      await act(async () => toggle.click())
      const setField = async (selector: string, value: string) => {
        const field = container.querySelector<HTMLInputElement>(selector)!
        await act(async () => {
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
            field,
            value,
          )
          field.dispatchEvent(new Event('input', { bubbles: true }))
        })
      }
      await setField('#condition-from', 'sender@example.org')
      await setField('#condition-domain', 'example.org')
      await setField('#condition-subject', 'invoice')
      await submitExtensions(container, '')
      expect(saveRules).toHaveBeenCalledWith(
        expect.objectContaining({
          body: expect.objectContaining({
            condition: {
              from: 'sender@example.org',
              from_domain: 'example.org',
              subject_contains: 'invoice',
            },
          }),
        }),
        expect.any(Object),
      )
    } finally {
      await cleanup()
    }
  })

  it('does not silently turn an enabled but empty condition into unconditional delivery', async () => {
    const { container, render, cleanup } = mountRules()
    try {
      await render('b')
      await act(async () =>
        container.querySelector<HTMLButtonElement>('#condition-enabled')!.click(),
      )
      await submitExtensions(container, '')
      expect(saveRules).not.toHaveBeenCalled()
      expect(container.querySelector('[role="alert"]')!.textContent).toMatch(
        /Enter a sender|Укажите отправителя/,
      )
    } finally {
      await cleanup()
    }
  })

  it('sends no condition when the toggle is off', async () => {
    const { container, render, cleanup } = mountRules()
    try {
      await render('b')
      await submitExtensions(container, '')
      expect(saveRules).toHaveBeenCalledWith(
        expect.objectContaining({ body: expect.objectContaining({ condition: null }) }),
        expect.any(Object),
      )
    } finally {
      await cleanup()
    }
  })

  it.each([
    ['a', 'true', false],
    ['b', 'false', true],
  ] as const)(
    'toggles spam quarantine for mailbox %s and saves it',
    async (id, initial, enabled) => {
      const { container, render, cleanup } = mountRules()
      try {
        await render(id)
        const toggle = container.querySelector<HTMLButtonElement>('#quarantine-spam')!
        expect(toggle.getAttribute('aria-checked')).toBe(initial)
        expect(toggle.getAttribute('aria-describedby')).toBe(
          'spam-quarantine-hint spam-classification-hint',
        )
        await act(async () => toggle.click())
        await submitExtensions(container, 'exe')
        expect(saveRules).toHaveBeenCalledWith(
          expect.objectContaining({
            body: expect.objectContaining({ quarantine_spam: enabled }),
          }),
          expect.any(Object),
        )
      } finally {
        await cleanup()
      }
    },
  )
})
