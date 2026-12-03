// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { toast } from 'sonner'

import { RulesPage } from './rules'

const api = vi.hoisted(() => ({
  getRules: vi.fn(),
  saveRules: vi.fn(),
  deleteRules: vi.fn(),
}))

vi.mock('./rules-api', () => api)
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }))

const managedRules = {
  keep_copy: true,
  forward_to: [],
  blocked_attachment_extensions: [],
  quarantine_spam: false,
  forward_window: null,
  condition: null,
  auto_reply: null,
}

function managedView() {
  return {
    rules: { ...managedRules },
    managed: true,
    other_active_script: null,
    script: null,
    default_utc_offset: '+0300',
  }
}

function setInputValue(input: HTMLInputElement | HTMLTextAreaElement, value: string) {
  const prototype =
    input instanceof HTMLTextAreaElement
      ? window.HTMLTextAreaElement.prototype
      : window.HTMLInputElement.prototype
  const setter = Object.getOwnPropertyDescriptor(prototype, 'value')?.set
  setter?.call(input, value)
  input.dispatchEvent(new window.Event('input', { bubbles: true }))
}

/** Locate an action button by its accessible text, independent of the catalogue wording. */
function buttonMatching(container: HTMLElement, pattern: RegExp): HTMLButtonElement | undefined {
  return Array.from(container.querySelectorAll('button')).find((button) =>
    pattern.test(button.textContent ?? ''),
  )
}

/** Open the removal confirmation and confirm it, waiting for the mutation to settle. */
async function confirmRemove(container: HTMLElement) {
  await act(async () => {
    buttonMatching(container, /remove rules/i)!.click()
  })
  const dialog = document.querySelector('[role="alertdialog"]') as HTMLElement
  await act(async () => {
    buttonMatching(dialog, /^delete$/i)!.click()
    await Promise.resolve()
  })
}

async function mount() {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () => {
    root.render(
      <I18nProvider>
        <RulesPage />
      </I18nProvider>,
    )
  })
  await act(async () => {
    await Promise.resolve()
  })
  return { container, root }
}

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset()
  vi.mocked(toast.error).mockReset()
  vi.mocked(toast.success).mockReset()
  api.getRules.mockResolvedValue(managedView())
  api.saveRules.mockImplementation((body, replaceActive) =>
    Promise.resolve({ ...managedView(), rules: body, replaceActive }),
  )
  api.deleteRules.mockResolvedValue(undefined)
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
  document.body.innerHTML = ''
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('RulesPage', () => {
  it.each(['+0300', '-0530'])(
    'uses the loaded %s default, including after delete',
    async (offset) => {
      api.getRules.mockResolvedValue({ ...managedView(), default_utc_offset: offset })
      api.saveRules.mockImplementation((body) =>
        Promise.resolve({ ...managedView(), default_utc_offset: offset, rules: body }),
      )
      const { container, root } = await mount()
      try {
        await act(async () => {
          container.querySelector<HTMLButtonElement>('#rules-auto-reply')!.click()
        })
        expect(container.textContent).toContain(offset === '+0300' ? 'GMT+03:00' : 'GMT-05:30')
        await act(async () => {
          buttonMatching(container, /save/i)!.click()
        })
        expect(api.saveRules).toHaveBeenLastCalledWith(
          expect.objectContaining({ auto_reply: expect.objectContaining({ utc_offset: offset }) }),
          false,
        )
        // The API response owns the default, just like the next GET would.
        await confirmRemove(container)
        await act(async () =>
          container.querySelector<HTMLButtonElement>('#rules-auto-reply')!.click(),
        )
        await act(async () => buttonMatching(container, /save/i)!.click())
        expect(api.saveRules).toHaveBeenLastCalledWith(
          expect.objectContaining({ auto_reply: expect.objectContaining({ utc_offset: offset }) }),
          false,
        )
      } finally {
        await act(async () => root.unmount())
      }
    },
  )

  it('preserves saved offsets and dates instead of replacing them with the new default', async () => {
    const window = { start_date: '2026-10-05', end_date: '2026-10-06', utc_offset: '+0000' }
    const reply = {
      subject: 'Away',
      body: 'Back soon',
      start_date: '2026-10-05',
      end_date: '2026-10-06',
      utc_offset: '-0530',
    }
    api.getRules.mockResolvedValue({
      ...managedView(),
      rules: {
        ...managedRules,
        forward_to: ['person@example.org'],
        forward_window: window,
        auto_reply: reply,
      },
    })
    const { container, root } = await mount()
    try {
      expect(container.textContent).toContain('GMT+00:00')
      expect(container.textContent).toContain('GMT-05:30')
      expect(container.querySelector('input[placeholder="+0000"]')).toBeNull()
      await act(async () => buttonMatching(container, /save/i)!.click())
      expect(api.saveRules).toHaveBeenCalledWith(
        expect.objectContaining({ forward_window: window, auto_reply: reply }),
        false,
      )
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('loads the user’s own rules without asking for a foreign account', async () => {
    const { container, root } = await mount()
    try {
      expect(api.getRules).toHaveBeenCalledTimes(1)
      expect(container.querySelector('#rules-extensions')).not.toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('saves normalised blocked extensions without replacing a managed script', async () => {
    const { container, root } = await mount()
    try {
      const extensions = container.querySelector<HTMLInputElement>('#rules-extensions')!
      await act(async () => {
        setInputValue(extensions, ' exe , BAT , exe ')
      })
      await act(async () => {
        buttonMatching(container, /save/i)!.click()
        await Promise.resolve()
      })
      expect(api.saveRules).toHaveBeenCalledWith(
        expect.objectContaining({ blocked_attachment_extensions: ['exe', 'BAT'] }),
        false,
      )
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('fails closed: a failed classification load never sends a replace request', async () => {
    api.getRules.mockRejectedValue(new Error('native rules unavailable'))
    const { container, root } = await mount()
    try {
      await act(async () => {
        buttonMatching(container, /save/i)!.click()
        await Promise.resolve()
      })
      expect(api.saveRules).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('keeps saving impossible until the classification resolves, then allows it', async () => {
    let resolveGet: (value: unknown) => void = () => {}
    api.getRules.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveGet = resolve
        }),
    )
    const { container, root } = await mount()
    try {
      const save = buttonMatching(container, /save/i)!
      expect(save.disabled).toBe(true)
      await act(async () => {
        save.click()
        await Promise.resolve()
      })
      expect(api.saveRules).not.toHaveBeenCalled()

      await act(async () => {
        resolveGet(managedView())
      })
      const enabled = buttonMatching(container, /save/i)!
      expect(enabled.disabled).toBe(false)
      await act(async () => {
        enabled.click()
        await Promise.resolve()
      })
      expect(api.saveRules).toHaveBeenCalledWith(expect.anything(), false)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('requires explicit confirmation before replacing a known foreign script', async () => {
    api.getRules.mockResolvedValue({
      rules: null,
      managed: false,
      default_utc_offset: '+0300',
      other_active_script: 'custom',
      script: 'keep;',
    })
    const { container, root } = await mount()
    try {
      expect(container.querySelector('[role="alert"]')).not.toBeNull()
      // A plain save must not overwrite a foreign script.
      await act(async () => {
        buttonMatching(container, /save/i)!.click()
        await Promise.resolve()
      })
      expect(api.saveRules).not.toHaveBeenCalledWith(expect.anything(), true)

      // Only the explicit confirmation authorizes the replacement.
      await act(async () => {
        buttonMatching(container, /replace/i)!.click()
        await Promise.resolve()
      })
      await act(async () => {
        buttonMatching(container, /save/i)!.click()
        await Promise.resolve()
      })
      expect(api.saveRules).toHaveBeenCalledWith(expect.anything(), true)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('requires confirmation before removing rules and lets Cancel abort without a mutation', async () => {
    const { container, root } = await mount()
    try {
      await act(async () => {
        buttonMatching(container, /remove rules/i)!.click()
        await Promise.resolve()
      })
      expect(api.deleteRules).not.toHaveBeenCalled()
      const dialog = document.querySelector('[role="alertdialog"]')
      expect(dialog).not.toBeNull()

      const cancel = buttonMatching(dialog as HTMLElement, /cancel/i)!
      await act(async () => {
        cancel.click()
        await Promise.resolve()
      })
      expect(api.deleteRules).not.toHaveBeenCalled()
      expect(document.querySelector('[role="alertdialog"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('removes rules once after confirmation and ignores a repeat while pending', async () => {
    let finish!: () => void
    api.deleteRules.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve
        }),
    )
    const { container, root } = await mount()
    try {
      await act(async () => buttonMatching(container, /remove rules/i)!.click())
      const confirm = buttonMatching(
        document.querySelector('[role="alertdialog"]') as HTMLElement,
        /^delete$/i,
      )!
      await act(async () => confirm.click())
      expect(api.deleteRules).toHaveBeenCalledTimes(1)
      expect(confirm.disabled).toBe(true)
      await act(async () => confirm.click())
      expect(api.deleteRules).toHaveBeenCalledTimes(1)

      await act(async () => {
        finish()
        await Promise.resolve()
      })
      expect(document.querySelector('[role="alertdialog"]')).toBeNull()
      expect(toast.success).toHaveBeenCalledWith('Rules removed.')
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('keeps the confirmation open with translated feedback when removal fails, then retries', async () => {
    api.deleteRules
      .mockRejectedValueOnce({ code: 'stalwart.unavailable', message: 'Unavailable' })
      .mockResolvedValueOnce(undefined)
    const { container, root } = await mount()
    try {
      await act(async () => buttonMatching(container, /remove rules/i)!.click())
      const confirm = () =>
        buttonMatching(document.querySelector('[role="alertdialog"]') as HTMLElement, /^delete$/i)!
      await act(async () => confirm().click())
      await act(async () => {
        await Promise.resolve()
      })
      expect(api.deleteRules).toHaveBeenCalledTimes(1)
      expect(toast.error).toHaveBeenCalledWith('The mail server is unavailable.')
      expect(document.querySelector('[role="alertdialog"]')).not.toBeNull()
      expect(confirm().disabled).toBe(false)

      await act(async () => confirm().click())
      await act(async () => {
        await Promise.resolve()
      })
      expect(api.deleteRules).toHaveBeenCalledTimes(2)
    } finally {
      await act(async () => root.unmount())
    }
  })
})
