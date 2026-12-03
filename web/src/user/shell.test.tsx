// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { toast } from 'sonner'

import { LANGUAGE_STORAGE_KEY, detectLanguage, findErrorMessage } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'

import { USER_PREFERENCES_KEY } from './preferences-api'
import { userSessionKey } from './session'
import { Shell } from './shell'

// The generated SDK is the only boundary mocked; session, cache and component logic run unchanged.
const sdk = vi.hoisted(() => ({
  me: vi.fn(),
  config: vi.fn(),
  logout: vi.fn(),
  userPreferencesGet: vi.fn(),
  userPreferencesPut: vi.fn(),
}))
const runtime = vi.hoisted(() => ({ setUserCsrfToken: vi.fn() }))
const themes = vi.hoisted(() => ({ setTheme: vi.fn() }))

vi.mock('@/api/user-generated/sdk.gen', () => sdk)
vi.mock('./api', () => runtime)
vi.mock('next-themes', () => ({ useTheme: () => ({ theme: 'system', setTheme: themes.setTheme }) }))
vi.mock('@tanstack/react-router', () => ({
  Outlet: () => <div data-testid="outlet" />,
}))

const WAIT = { timeout: 2000 } as const

function ok(data: unknown) {
  return { data, response: { ok: true, status: 200 } }
}

function failure(status: number, code: string) {
  return {
    response: { ok: false, status, statusText: 'error' },
    error: { code, message: code },
  }
}

const profile = {
  issuer: 'https://example.com',
  subject: 'test',
  username: 'test',
  name: 'Test',
  csrf_token: 'synthetic',
}

const storedPreferences = {
  locale: 'en',
  theme: 'system',
  density: 'comfortable',
  messages_per_page: 25,
  default_folder: null,
}

function buttonMatching(container: HTMLElement, pattern: RegExp): HTMLButtonElement | undefined {
  return Array.from(container.querySelectorAll('button')).find((button) =>
    pattern.test(button.textContent ?? ''),
  )
}

/** The header's language/colour-mode menus expose their purpose as the accessible name. */
function menuTrigger(container: HTMLElement, label: string): HTMLButtonElement | null {
  return container.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)
}

/** Radix opens its menu on an untrusted primary pointerdown; a click alone would not. */
async function openMenu(trigger: HTMLElement) {
  await act(async () => {
    trigger.dispatchEvent(
      new window.MouseEvent('pointerdown', { bubbles: true, cancelable: true, button: 0 }),
    )
  })
}

function menuItem(text: string, role = 'menuitem'): HTMLElement {
  const found = Array.from(document.querySelectorAll<HTMLElement>(`[role="${role}"]`)).find(
    (element) => element.textContent === text,
  )
  if (!found) throw new Error(`menu item "${text}" not found`)
  return found
}

async function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider>
          <Shell />
        </I18nProvider>
      </QueryClientProvider>,
    )
  })
  return { container, root, client }
}

beforeEach(() => {
  for (const fn of Object.values(sdk)) fn.mockReset()
  runtime.setUserCsrfToken.mockReset()
  themes.setTheme.mockReset()
  sdk.me.mockResolvedValue(ok(profile))
  sdk.config.mockResolvedValue(ok({ configured: true }))
  sdk.logout.mockResolvedValue(ok(undefined))
  sdk.userPreferencesGet.mockResolvedValue(ok({ ...storedPreferences }))
  sdk.userPreferencesPut.mockImplementation(({ body }) => Promise.resolve(ok(body)))
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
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
  toast.dismiss()
  document.body.innerHTML = ''
  localStorage.clear()
  document.documentElement.removeAttribute('data-density')
  document.documentElement.classList.remove('density-compact', 'density-comfortable')
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('Shell session resilience', () => {
  it('renders one notification host and the translated export failure in the personal shell', async () => {
    const { container, root } = await mount()
    try {
      await vi.waitFor(
        () => expect(container.querySelector('[data-testid="outlet"]')).not.toBeNull(),
        WAIT,
      )
      const message = findErrorMessage('en', 'contact.export_uid_missing')!
      await act(async () => {
        toast.error(message)
      })
      await vi.waitFor(() => expect(container.textContent).toContain(message), WAIT)
      expect(container.querySelectorAll('[data-sonner-toaster]')).toHaveLength(1)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('keeps sign-out reachable and the established CSRF through a focus refetch 502', async () => {
    const { container, root, client } = await mount()
    try {
      await vi.waitFor(
        () => expect(container.querySelector('[data-testid="outlet"]')).not.toBeNull(),
        WAIT,
      )
      expect(runtime.setUserCsrfToken).toHaveBeenCalledWith('synthetic')

      // A transient upstream failure during a focus refetch must not erase the local session.
      sdk.me.mockResolvedValue(failure(502, 'upstream.error'))
      await act(async () => {
        await client.refetchQueries({ queryKey: userSessionKey })
      })
      await vi.waitFor(() => expect(container.querySelector('[role="alert"]')).not.toBeNull(), WAIT)
      expect(buttonMatching(container, /sign ?out|выйти/i)).not.toBeUndefined()
      expect(runtime.setUserCsrfToken).not.toHaveBeenCalledWith(null)
      expect(container.querySelector('[data-testid="outlet"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('keeps sign-out reachable and the CSRF through a native-authority 403, and logout uses it', async () => {
    // jsdom cannot navigate; the local logout would otherwise warn on `location.assign`.
    vi.stubGlobal('location', { pathname: '/mail', assign: vi.fn(), replace: vi.fn() })
    const { container, root, client } = await mount()
    try {
      await vi.waitFor(
        () => expect(container.querySelector('[data-testid="outlet"]')).not.toBeNull(),
        WAIT,
      )
      expect(runtime.setUserCsrfToken).toHaveBeenCalledWith('synthetic')

      // A valid local session whose native personal binding/authority is rejected is a 403
      // (auth.forbidden), not an expired local session: keep the chrome, CSRF and local sign-out.
      sdk.me.mockResolvedValue(failure(403, 'auth.forbidden'))
      await act(async () => {
        await client.refetchQueries({ queryKey: userSessionKey })
      })
      await vi.waitFor(() => expect(container.querySelector('[role="alert"]')).not.toBeNull(), WAIT)
      expect(runtime.setUserCsrfToken).not.toHaveBeenCalledWith(null)
      const signOut = buttonMatching(container, /sign ?out|выйти/i)
      expect(signOut).not.toBeUndefined()
      await act(async () => {
        signOut!.click()
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(sdk.logout).toHaveBeenCalledTimes(1), WAIT)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('clears the cached identity and CSRF only on a definitive unauthorized answer', async () => {
    const assign = vi.fn()
    vi.stubGlobal('location', { pathname: '/mail', assign })
    const { root, client } = await mount()
    try {
      await vi.waitFor(
        () => expect(runtime.setUserCsrfToken).toHaveBeenCalledWith('synthetic'),
        WAIT,
      )
      sdk.me.mockResolvedValue(failure(401, 'session.unauthorized'))
      await act(async () => {
        await client.refetchQueries({ queryKey: userSessionKey })
      })
      await vi.waitFor(() => expect(runtime.setUserCsrfToken).toHaveBeenCalledWith(null), WAIT)
      // The shared policy redirects with `assign`, matching logout and the native-401 path.
      await vi.waitFor(() => expect(assign).toHaveBeenCalledWith('/sign-in'), WAIT)
      expect(client.getQueryData(userSessionKey)).toBeUndefined()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('keeps sign-out reachable while presentation is pending and disables the preference menus', async () => {
    let resolveGet: (value: unknown) => void = () => {}
    sdk.userPreferencesGet.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveGet = resolve
        }),
    )
    const { container, root, client } = await mount()
    try {
      await act(async () => {
        await vi.waitFor(
          () => expect(client.getQueryState(USER_PREFERENCES_KEY)?.fetchStatus).toBe('fetching'),
          WAIT,
        )
      })
      expect(menuTrigger(container, 'Language')?.disabled).toBe(true)
      expect(menuTrigger(container, 'Colour mode')?.disabled).toBe(true)
      expect(buttonMatching(container, /sign ?out|выйти/i)?.disabled).toBe(false)
      await act(async () => {
        resolveGet(ok({ ...storedPreferences }))
      })
      await vi.waitFor(() => expect(menuTrigger(container, 'Language')?.disabled).toBe(false), WAIT)
      expect(menuTrigger(container, 'Colour mode')?.disabled).toBe(false)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('does not loop on a failed initial preferences read and can log out during that outage', async () => {
    const assign = vi.fn()
    vi.stubGlobal('location', { pathname: '/mail', assign })
    sdk.userPreferencesGet.mockResolvedValue(failure(502, 'stalwart.unavailable'))
    const { container, root, client } = await mount()
    try {
      await vi.waitFor(
        () => expect(client.getQueryState(USER_PREFERENCES_KEY)?.status).toBe('error'),
        WAIT,
      )
      const signOut = buttonMatching(container, /sign ?out|выйти/i)
      expect(signOut?.disabled).toBe(false)
      expect(container.querySelector('[data-testid="outlet"]')).not.toBeNull()
      expect(menuTrigger(container, 'Language')?.disabled).toBe(true)
      expect(sdk.userPreferencesGet).toHaveBeenCalledTimes(1)
      await act(async () => signOut!.click())
      await vi.waitFor(() => expect(assign).toHaveBeenCalledWith('/sign-in'), WAIT)
      expect(sdk.logout).toHaveBeenCalledTimes(1)
      expect(runtime.setUserCsrfToken).toHaveBeenCalledWith(null)
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toBeUndefined()
      expect(client.getQueryData(userSessionKey)).toBeUndefined()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('selects the locale through canonical persisted preferences, not the context alone', async () => {
    const { container, root, client } = await mount()
    try {
      const trigger = await vi.waitFor(() => {
        const found = menuTrigger(container, 'Language')
        if (!found) throw new Error('language menu not rendered')
        expect(found.disabled).toBe(false)
        return found
      }, WAIT)
      await openMenu(trigger)
      await act(async () => {
        menuItem('Русский').click()
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      // Persisted through the shared preferences document, not a context-only mutation.
      expect(sdk.userPreferencesPut).toHaveBeenCalledWith({
        body: { ...storedPreferences, locale: 'ru' },
      })
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toMatchObject({ locale: 'ru' })
      // Rendered locale follows the shared cache.
      await vi.waitFor(() => expect(document.documentElement.lang).toBe('ru'), WAIT)
      expect(menuTrigger(container, 'Язык')).not.toBeNull()

      // A later shared-cache update does not resurrect the old language.
      await act(async () => {
        client.setQueryData(USER_PREFERENCES_KEY, {
          ...storedPreferences,
          locale: 'ru',
          messages_per_page: 50,
        })
      })
      await vi.waitFor(() => expect(document.documentElement.lang).toBe('ru'), WAIT)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('returns the language to browser detection with the explicit auto choice', async () => {
    sdk.userPreferencesGet.mockResolvedValue(ok({ ...storedPreferences, locale: 'ru' }))
    const { container, root } = await mount()
    try {
      const trigger = await vi.waitFor(() => {
        const found = menuTrigger(container, 'Язык')
        if (!found) throw new Error('language menu not rendered')
        expect(found.disabled).toBe(false)
        return found
      }, WAIT)
      expect(trigger.textContent?.toLowerCase()).toContain('ru')
      await openMenu(trigger)
      await act(async () => {
        menuItem('Авто (по браузеру)').click()
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      // `auto` persists literally; the rendered language is whatever the browser reports and
      // the device stops remembering an explicit choice.
      expect(sdk.userPreferencesPut).toHaveBeenCalledWith({
        body: { ...storedPreferences, locale: 'auto' },
      })
      const detected = detectLanguage(navigator.language)
      await vi.waitFor(() => expect(document.documentElement.lang).toBe(detected), WAIT)
      expect(localStorage.getItem(LANGUAGE_STORAGE_KEY)).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('switches the colour mode at once and persists it with the shared writer', async () => {
    const { container, root } = await mount()
    try {
      const trigger = await vi.waitFor(() => {
        const found = menuTrigger(container, 'Colour mode')
        if (!found) throw new Error('theme menu not rendered')
        expect(found.disabled).toBe(false)
        return found
      }, WAIT)
      await openMenu(trigger)
      await act(async () => {
        menuItem('Dark', 'menuitemradio').click()
        await Promise.resolve()
      })
      expect(themes.setTheme).toHaveBeenCalledWith('dark')
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      expect(sdk.userPreferencesPut).toHaveBeenCalledWith({
        body: { ...storedPreferences, theme: 'dark' },
      })
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('reverts the colour mode when the preference save fails', async () => {
    sdk.userPreferencesPut.mockResolvedValue(failure(502, 'upstream.error'))
    const { container, root } = await mount()
    try {
      const trigger = await vi.waitFor(() => {
        const found = menuTrigger(container, 'Colour mode')
        if (!found) throw new Error('theme menu not rendered')
        expect(found.disabled).toBe(false)
        return found
      }, WAIT)
      await openMenu(trigger)
      await act(async () => {
        menuItem('Dark', 'menuitemradio').click()
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      // The optimistic application is rolled back to the stored mode once the save is refused.
      expect(themes.setTheme).toHaveBeenCalledWith('dark')
      await vi.waitFor(() => expect(themes.setTheme).toHaveBeenCalledWith('system'), WAIT)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('reverts the language when the preference save fails', async () => {
    sdk.userPreferencesPut.mockResolvedValue(failure(502, 'upstream.error'))
    const { container, root } = await mount()
    try {
      const trigger = await vi.waitFor(() => {
        const found = menuTrigger(container, 'Language')
        if (!found) throw new Error('language menu not rendered')
        expect(found.disabled).toBe(false)
        return found
      }, WAIT)
      await openMenu(trigger)
      await act(async () => {
        menuItem('Русский').click()
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      // The stored document still says en: the device must come back to it.
      await vi.waitFor(() => expect(document.documentElement.lang).toBe('en'), WAIT)
      expect(localStorage.getItem(LANGUAGE_STORAGE_KEY)).toBe('en')
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('disables the menus while a preference save is in flight', async () => {
    let release: (value: unknown) => void = () => {}
    sdk.userPreferencesPut.mockImplementation(
      () =>
        new Promise((resolve) => {
          release = resolve
        }),
    )
    const { container, root } = await mount()
    try {
      const trigger = await vi.waitFor(() => {
        const found = menuTrigger(container, 'Language')
        if (!found) throw new Error('language menu not rendered')
        expect(found.disabled).toBe(false)
        return found
      }, WAIT)
      await openMenu(trigger)
      await act(async () => {
        menuItem('Русский').click()
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      // The choice applies immediately, so the menu already speaks the new language.
      await vi.waitFor(() => expect(menuTrigger(container, 'Язык')?.disabled).toBe(true), WAIT)
      await act(async () => {
        release(ok({ ...storedPreferences, locale: 'ru' }))
        await Promise.resolve()
      })
      await vi.waitFor(() => {
        const saved = menuTrigger(container, 'Язык')
        expect(saved).not.toBeNull()
        expect(saved?.disabled).toBe(false)
        expect(saved?.textContent?.toLowerCase()).toContain('ru')
      }, WAIT)
    } finally {
      await act(async () => root.unmount())
    }
  })
})
