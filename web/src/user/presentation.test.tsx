// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { LANGUAGE_STORAGE_KEY, USER_LANGUAGE_STORAGE_KEY, detectLanguage } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'

import { USER_PREFERENCES_KEY, useUserPreferences } from './preferences-api'
import { UserPresentation } from './presentation'

// The generated SDK is mocked; the real query, cache and wrapper logic run unchanged.
const sdk = vi.hoisted(() => ({ userPreferencesGet: vi.fn(), userPreferencesPut: vi.fn() }))
vi.mock('@/api/user-generated/sdk.gen', () => sdk)

const theme = vi.hoisted(() => ({ setTheme: vi.fn() }))
vi.mock('next-themes', () => ({
  useTheme: () => ({ theme: 'system', setTheme: theme.setTheme }),
}))

/** Bounded predicate wait (2 s): the query notification batch has no fixed flush count. */
const WAIT = { timeout: 2000 } as const

function ok(data: unknown) {
  return { data, response: { ok: true } }
}

function PageSize() {
  const preferences = useUserPreferences()
  return <span data-testid="page-size">{String(preferences.messages_per_page)}</span>
}

function pageSize(container: HTMLElement): string | undefined {
  return container.querySelector('[data-testid="page-size"]')?.textContent ?? undefined
}

async function mount(client: QueryClient) {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider storageKey={USER_LANGUAGE_STORAGE_KEY}>
          <UserPresentation>
            <PageSize />
          </UserPresentation>
        </I18nProvider>
      </QueryClientProvider>,
    )
  })
  return { container, root }
}

beforeEach(() => {
  sdk.userPreferencesGet.mockReset()
  sdk.userPreferencesPut.mockReset()
  theme.setTheme.mockReset()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.setItem(USER_LANGUAGE_STORAGE_KEY, 'en')
})

afterEach(() => {
  document.body.innerHTML = ''
  localStorage.clear()
  document.documentElement.removeAttribute('data-density')
  document.documentElement.classList.remove('density-compact', 'density-comfortable')
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('UserPresentation', () => {
  it('keeps children mounted with defaults while presentation is pending, then applies the document', async () => {
    let resolveGet: (value: unknown) => void = () => {}
    sdk.userPreferencesGet.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveGet = resolve
        }),
    )
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const { container, root } = await mount(client)
    try {
      await vi.waitFor(() => expect(pageSize(container)).toBe('25'), WAIT)
      expect(container.querySelector('[role="status"]')).toBeNull()

      await act(async () => {
        resolveGet(
          ok({
            locale: 'ru',
            theme: 'dark',
            density: 'compact',
            messages_per_page: 50,
            default_folder: null,
          }),
        )
      })
      await vi.waitFor(() => expect(pageSize(container)).toBe('50'), WAIT)
      await vi.waitFor(() => expect(document.documentElement.lang).toBe('ru'), WAIT)
      await vi.waitFor(() => expect(theme.setTheme).toHaveBeenCalledWith('dark'), WAIT)
      await vi.waitFor(() => expect(document.documentElement.dataset.density).toBe('compact'), WAIT)
      expect(sdk.userPreferencesGet).toHaveBeenCalledTimes(1)
      expect(document.documentElement.classList.contains('density-compact')).toBe(true)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('clears only the webmail language when the account follows the browser', async () => {
    localStorage.setItem(USER_LANGUAGE_STORAGE_KEY, 'ru')
    localStorage.setItem(LANGUAGE_STORAGE_KEY, 'ru')
    sdk.userPreferencesGet.mockResolvedValue(
      ok({
        locale: 'auto',
        theme: 'system',
        density: 'comfortable',
        messages_per_page: 25,
        default_folder: null,
      }),
    )
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const { container, root } = await mount(client)
    try {
      await vi.waitFor(() => expect(pageSize(container)).toBe('25'), WAIT)
      const detected = detectLanguage(navigator.language)
      await vi.waitFor(() => expect(document.documentElement.lang).toBe(detected), WAIT)
      expect(localStorage.getItem(USER_LANGUAGE_STORAGE_KEY)).toBeNull()
      expect(localStorage.getItem(LANGUAGE_STORAGE_KEY)).toBe('ru')
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('reapplies locale, theme and density when the shared cache changes', async () => {
    sdk.userPreferencesGet.mockResolvedValue(
      ok({
        locale: 'en',
        theme: 'light',
        density: 'comfortable',
        messages_per_page: 25,
        default_folder: null,
      }),
    )
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const { container, root } = await mount(client)
    try {
      await vi.waitFor(() => expect(pageSize(container)).toBe('25'), WAIT)
      await vi.waitFor(
        () => expect(document.documentElement.dataset.density).toBe('comfortable'),
        WAIT,
      )

      client.setQueryData(USER_PREFERENCES_KEY, {
        locale: 'ru',
        theme: 'dark',
        density: 'compact',
        messages_per_page: 10,
        default_folder: 'archive',
      })
      await vi.waitFor(() => expect(pageSize(container)).toBe('10'), WAIT)
      await vi.waitFor(() => expect(theme.setTheme).toHaveBeenCalledWith('dark'), WAIT)
      await vi.waitFor(() => expect(document.documentElement.dataset.density).toBe('compact'), WAIT)
      expect(document.documentElement.classList.contains('density-compact')).toBe(true)
      expect(document.documentElement.classList.contains('density-comfortable')).toBe(false)
      expect(sdk.userPreferencesGet).toHaveBeenCalledTimes(1)
    } finally {
      await act(async () => root.unmount())
    }
  })
})
