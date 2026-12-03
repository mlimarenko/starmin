// @vitest-environment jsdom
import { act, createRef, useImperativeHandle } from 'react'
import type { RefObject } from 'react'
import { createRoot } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'

import { USER_PREFERENCES_KEY, usePreferencesMutation } from './preferences-api'
import type { Preferences } from './preferences-api'
import { UserPresentation } from './presentation'
import { PreferencesPage } from './preferences'

// The generated SDK is mocked; the real query, cache and page logic run unchanged.
const sdk = vi.hoisted(() => ({ userPreferencesGet: vi.fn(), userPreferencesPut: vi.fn() }))
const foldersApi = vi.hoisted(() => ({ listFolders: vi.fn() }))
vi.mock('@/api/user-generated/sdk.gen', () => sdk)
vi.mock('./mail-api', () => foldersApi)
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }))
vi.mock('next-themes', () => ({ useTheme: () => ({ theme: 'system', setTheme: vi.fn() }) }))

/** Two native folders, one nested, so the picker's ancestry label is observable. */
const folderList = [
  { id: 'inbox-id', name: 'Inbox', role: 'inbox', total: 3, unread: 1 },
  { id: 'archive-id', name: 'Archive', parent_id: 'inbox-id', total: 0, unread: 0 },
]

/** Bounded predicate wait (2 s): the query notification batch has no fixed flush count. */
const WAIT = { timeout: 2000 } as const

function ok(data: unknown) {
  return { data, response: { ok: true } }
}

const stored = {
  locale: 'ru',
  theme: 'dark',
  density: 'compact',
  messages_per_page: 50,
  default_folder: 'inbox-id',
}

/** Choose one option on the native folder select and notify React. */
function chooseFolder(container: HTMLElement, value: string) {
  const select = folderSelect(container)
  if (!select) throw new Error('folder select not found')
  const setter = Object.getOwnPropertyDescriptor(
    Object.getPrototypeOf(select) as object,
    'value',
  )?.set
  setter?.call(select, value)
  select.dispatchEvent(new window.Event('change', { bubbles: true }))
}

/** Locate the save action by its label in either catalogue language. */
function saveButton(container: HTMLElement): HTMLButtonElement {
  const found = Array.from(container.querySelectorAll('button')).find((button) =>
    /save|сохран/i.test(button.textContent ?? ''),
  )
  if (!found) throw new Error('save button not found')
  return found
}

/** Publishes the shared writer's `mutate` so a regression can fire a programmatic locale write. */
interface LocaleHandle {
  mutate(edits: Partial<Preferences>): void
}

function LocaleWriter({ handle }: { handle: RefObject<LocaleHandle | null> }) {
  const save = usePreferencesMutation()
  useImperativeHandle(handle, () => ({ mutate: (edits) => save.mutate(edits) }), [save])
  return null
}

/** Deferred PUTs: each call resolves only when its resolver is invoked. */
function deferredPut() {
  const resolvers: Array<(value: unknown) => void> = []
  const bodies: Array<Record<string, unknown>> = []
  const impl = ({ body }: { body: Record<string, unknown> }) => {
    bodies.push(body)
    return new Promise((resolve) => resolvers.push(resolve))
  }
  return { impl, resolvers, bodies }
}

const folderSelect = (container: HTMLElement) =>
  container.querySelector<HTMLSelectElement>('#preferences-default-folder')

/** Wait for the page's data, independently of the presentation effects. */
async function waitForStoredFolder(container: HTMLElement) {
  await vi.waitFor(() => expect(folderSelect(container)?.value).toBe('inbox-id'), WAIT)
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
          <UserPresentation>
            <PreferencesPage />
          </UserPresentation>
        </I18nProvider>
      </QueryClientProvider>,
    )
  })
  return { container, root, client }
}

/** Mounts the page without the presentation wrapper, so the page's own write path is observable. */
async function mountPage() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider>
          <PreferencesPage />
        </I18nProvider>
      </QueryClientProvider>,
    )
  })
  return { container, root, client }
}

/** Mounts the Settings page beside a programmatic locale writer on the SAME QueryClient. */
async function mountTwoWriters() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  const handle = createRef<LocaleHandle>()
  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider>
          <PreferencesPage />
          <LocaleWriter handle={handle} />
        </I18nProvider>
      </QueryClientProvider>,
    )
  })
  return { container, root, client, handle }
}

beforeEach(() => {
  sdk.userPreferencesGet.mockReset()
  sdk.userPreferencesPut.mockReset()
  foldersApi.listFolders.mockReset()
  sdk.userPreferencesGet.mockResolvedValue(ok({ ...stored }))
  sdk.userPreferencesPut.mockImplementation(({ body }) => Promise.resolve(ok(body)))
  foldersApi.listFolders.mockResolvedValue(folderList.map((folder) => ({ ...folder })))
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
  document.documentElement.removeAttribute('data-density')
  document.documentElement.classList.remove('density-compact', 'density-comfortable')
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('PreferencesPage', () => {
  it('offers readable hierarchical folders instead of asking for their ids', async () => {
    const { container, root } = await mountPage()
    try {
      await waitForStoredFolder(container)
      const options = [...folderSelect(container)!.options]
      expect(options.map((option) => option.textContent)).toEqual([
        'Inbox (default)',
        'Inbox',
        'Inbox / Archive',
      ])
      expect(container.textContent).not.toContain('inbox-id')
      expect(container.textContent).not.toContain('Folder ID')
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('keeps stored folder and other settings saveable when the optional folder list fails', async () => {
    foldersApi.listFolders.mockRejectedValue(new Error('offline'))
    const { container, root } = await mountPage()
    try {
      await waitForStoredFolder(container)
      expect(folderSelect(container)!.selectedOptions[0].textContent).toBe(
        'Saved folder (unavailable)',
      )
      expect(container.textContent).not.toContain('inbox-id')
      expect(saveButton(container).disabled).toBe(false)
      await act(async () => saveButton(container).click())
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      expect(sdk.userPreferencesPut.mock.calls[0][0].body).toEqual(stored)
    } finally {
      await act(async () => root.unmount())
    }
  })
  it('reads the stored preferences from the shared cache', async () => {
    const { container, root } = await mount()
    try {
      await waitForStoredFolder(container)
      expect(sdk.userPreferencesGet).toHaveBeenCalledTimes(1)
      const locale = container.querySelector('#preferences-locale')
      expect(locale).not.toBeNull()
      // Page data and the shared locale effect settle independently; assert the actual effect.
      await vi.waitFor(() => expect(document.documentElement.lang).toBe('ru'), WAIT)
      // Label keys resolve to strings, never to the catalogue object itself.
      expect(container.textContent).not.toContain('[object Object]')
      expect(locale?.getAttribute('aria-label')).toBeTruthy()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('saves the edited default folder and feeds the shared cache', async () => {
    const { container, root, client } = await mount()
    try {
      await waitForStoredFolder(container)
      await act(async () => {
        chooseFolder(container, 'archive-id')
      })
      await act(async () => {
        saveButton(container).click()
      })
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      expect(sdk.userPreferencesPut).toHaveBeenCalledWith({
        body: {
          locale: 'ru',
          theme: 'dark',
          density: 'compact',
          messages_per_page: 50,
          default_folder: 'archive-id',
        },
      })
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toEqual({
        locale: 'ru',
        theme: 'dark',
        density: 'compact',
        messages_per_page: 50,
        default_folder: 'archive-id',
      })
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('omits an emptied default folder instead of sending an empty id', async () => {
    const { container, root } = await mount()
    try {
      await waitForStoredFolder(container)
      await act(async () => {
        chooseFolder(container, '__default')
      })
      await act(async () => {
        saveButton(container).click()
      })
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      const sent = sdk.userPreferencesPut.mock.calls[0][0] as { body: Record<string, unknown> }
      expect(sent.body.default_folder).toBeUndefined()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('fails closed before the authoritative document loads', async () => {
    let resolveGet: (value: unknown) => void = () => {}
    sdk.userPreferencesGet.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveGet = resolve
        }),
    )
    const { container, root, client } = await mountPage()
    try {
      // While the read is pending the form cannot accept changes and Save cannot be pressed.
      await vi.waitFor(
        () => expect(client.getQueryState(USER_PREFERENCES_KEY)?.fetchStatus).toBe('fetching'),
        WAIT,
      )
      expect(saveButton(container).disabled).toBe(true)
      expect(folderSelect(container)!.disabled).toBe(true)
      await act(async () => {
        saveButton(container).click()
        await Promise.resolve()
      })
      expect(sdk.userPreferencesPut).not.toHaveBeenCalled()

      // Resolve the stored document: only authoritative values reach the form.
      await act(async () => {
        resolveGet(ok({ ...stored }))
      })
      await waitForStoredFolder(container)
      expect(saveButton(container).disabled).toBe(false)
      expect(folderSelect(container)!.disabled).toBe(false)
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toEqual({ ...stored })
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('fails closed on a failed read and never PUTs presentation defaults', async () => {
    sdk.userPreferencesGet.mockResolvedValue({
      response: { ok: false, status: 502, statusText: 'error' },
      error: { code: 'stalwart.unavailable', message: 'unavailable' },
    })
    const { container, root, client } = await mountPage()
    try {
      await vi.waitFor(
        () => expect(client.getQueryState(USER_PREFERENCES_KEY)?.status).toBe('error'),
        WAIT,
      )
      expect(saveButton(container).disabled).toBe(true)
      expect(folderSelect(container)!.disabled).toBe(true)
      await act(async () => {
        saveButton(container).click()
        await Promise.resolve()
      })
      expect(sdk.userPreferencesPut).not.toHaveBeenCalled()
      // A failed read never seeds the fallback defaults into the shared cache.
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toBeUndefined()
      // The failed read shows a visible alert, not a permanent loading status.
      await vi.waitFor(() => expect(container.querySelector('[role="alert"]')).not.toBeNull(), WAIT)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('preserves every untouched stored field when one setting is saved', async () => {
    const { container, root, client } = await mount()
    try {
      await waitForStoredFolder(container)
      // Change only the default folder; theme/density/page/locale stay as loaded.
      await act(async () => {
        chooseFolder(container, 'archive-id')
      })
      await act(async () => {
        saveButton(container).click()
      })
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      expect(sdk.userPreferencesPut).toHaveBeenCalledWith({
        body: {
          locale: 'ru',
          theme: 'dark',
          density: 'compact',
          messages_per_page: 50,
          default_folder: 'archive-id',
        },
      })
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toMatchObject({
        theme: 'dark',
        density: 'compact',
        messages_per_page: 50,
      })
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('serializes a Settings save and a programmatic locale write; the second merges the first', async () => {
    // Settings saves the folder first (deferred), then the shell fires a locale write.
    sdk.userPreferencesGet.mockResolvedValue(ok({ ...stored }))
    const put = deferredPut()
    sdk.userPreferencesPut.mockImplementation(put.impl)
    const { container, root, client, handle } = await mountTwoWriters()
    try {
      await waitForStoredFolder(container)
      await act(async () => {
        chooseFolder(container, 'archive-id')
      })
      await act(async () => {
        saveButton(container).click()
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(put.bodies.length).toBe(1), WAIT)

      // The locale writer fires while the folder save is unresolved: it must queue, not run.
      await act(async () => {
        handle.current!.mutate({ locale: 'en' })
        await Promise.resolve()
      })
      expect(put.bodies.length).toBe(1)

      // Resolve the first: the queued locale write carries the first's confirmed document.
      await act(async () => {
        put.resolvers[0](ok({ ...stored, default_folder: 'archive-id' }))
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(put.bodies.length).toBe(2), WAIT)
      expect(put.bodies[1]).toEqual({ ...stored, default_folder: 'archive-id', locale: 'en' })
      // Untouched fields survive both writers.
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toMatchObject({
        theme: 'dark',
        density: 'compact',
        messages_per_page: 50,
      })
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('serializes the reverse order: a programmatic locale write then a queued programmatic save', async () => {
    sdk.userPreferencesGet.mockResolvedValue(ok({ ...stored }))
    const put = deferredPut()
    sdk.userPreferencesPut.mockImplementation(put.impl)
    const { container, root, client, handle } = await mountTwoWriters()
    try {
      await waitForStoredFolder(container)
      // Locale write first (deferred).
      await act(async () => {
        handle.current!.mutate({ locale: 'en' })
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(put.bodies.length).toBe(1), WAIT)

      // A second programmatic writer (the Settings overlay) queues behind the first.
      await act(async () => {
        handle.current!.mutate({ default_folder: 'archive-id' })
        await Promise.resolve()
      })
      expect(put.bodies.length).toBe(1)

      await act(async () => {
        put.resolvers[0](ok({ ...stored, locale: 'en' }))
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(put.bodies.length).toBe(2), WAIT)
      expect(put.bodies[1]).toEqual({ ...stored, locale: 'en', default_folder: 'archive-id' })
      // Resolve the queued writer too: its confirmed response feeds the shared cache.
      await act(async () => {
        put.resolvers[1](ok(put.bodies[1]))
        await Promise.resolve()
      })
      await vi.waitFor(
        () =>
          expect(client.getQueryData(USER_PREFERENCES_KEY)).toMatchObject({
            locale: 'en',
            theme: 'dark',
            density: 'compact',
            messages_per_page: 50,
            default_folder: 'archive-id',
          }),
        WAIT,
      )
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('disables the form and the save control while any writer is in flight or queued', async () => {
    sdk.userPreferencesGet.mockResolvedValue(ok({ ...stored }))
    const put = deferredPut()
    sdk.userPreferencesPut.mockImplementation(put.impl)
    const { container, root, handle } = await mountTwoWriters()
    try {
      await waitForStoredFolder(container)
      expect(saveButton(container).disabled).toBe(false)
      await act(async () => {
        handle.current!.mutate({ locale: 'en' })
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(put.bodies.length).toBe(1), WAIT)
      // Shared busy locks the whole form so no new edit can be entered and lost.
      await vi.waitFor(() => expect(saveButton(container).disabled).toBe(true), WAIT)
      expect(folderSelect(container)!.disabled).toBe(true)
      await act(async () => {
        put.resolvers[0](ok({ ...stored, locale: 'en' }))
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(saveButton(container).disabled).toBe(false), WAIT)
      expect(folderSelect(container)!.disabled).toBe(false)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('does not resurrect a cleared cache when a late save resolves', async () => {
    sdk.userPreferencesGet.mockResolvedValue(ok({ ...stored }))
    const put = deferredPut()
    sdk.userPreferencesPut.mockImplementation(put.impl)
    // Writer-only mount (no live preferences observer), as after a logout navigation.
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    const handle = createRef<LocaleHandle>()
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <I18nProvider>
            <LocaleWriter handle={handle} />
          </I18nProvider>
        </QueryClientProvider>,
      )
    })
    try {
      // Seed the authoritative document, then start a deferred write.
      client.setQueryData(USER_PREFERENCES_KEY, { ...stored })
      await act(async () => {
        handle.current!.mutate({ locale: 'en' })
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(put.bodies.length).toBe(1), WAIT)
      // A logout-style clear drops the whole personal cache while the PUT is in flight.
      client.removeQueries({ queryKey: USER_PREFERENCES_KEY })
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toBeUndefined()
      await act(async () => {
        put.resolvers[0](ok({ ...stored, locale: 'en' }))
        await Promise.resolve()
      })
      // The late response must not recreate the cleared entry.
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toBeUndefined()
    } finally {
      await act(async () => root.unmount())
    }
  })
})
