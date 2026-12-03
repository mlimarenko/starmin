// @vitest-environment jsdom
import { act, createRef, useImperativeHandle } from 'react'
import type { RefObject } from 'react'
import { createRoot } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import {
  USER_PREFERENCES_KEY,
  usePreferencesQuery,
  usePreferencesMutation,
  usePreferencesBusy,
} from './preferences-api'
import type { Preferences } from './preferences-api'

// The generated SDK is the only boundary mocked; the real query, cache and mutation run unchanged.
const sdk = vi.hoisted(() => ({ userPreferencesGet: vi.fn(), userPreferencesPut: vi.fn() }))
vi.mock('@/api/user-generated/sdk.gen', () => sdk)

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

// A stored document whose non-locale fields differ from the built-in presentation defaults.
const saved = {
  locale: 'en',
  theme: 'dark',
  density: 'compact',
  messages_per_page: 50,
  default_folder: 'inbox-id',
}

/** Mounts the shared read and the shared writer together, as the shell toggle does. */
function Harness() {
  const preferences = usePreferencesQuery()
  const busy = usePreferencesBusy()
  const save = usePreferencesMutation()
  return (
    <button
      type="button"
      disabled={!preferences.data || busy}
      onClick={() => save.mutate({ locale: 'ru' })}
    >
      change locale
    </button>
  )
}

async function mount(client: QueryClient) {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <Harness />
      </QueryClientProvider>,
    )
  })
  return { container, root }
}

function clickChange(container: HTMLElement) {
  return act(async () => {
    container.querySelector('button')!.click()
    await Promise.resolve()
  })
}

/**
 * Publishes the real mutation's `mutate` through a React ref, so a regression can invoke it
 * programmatically (bypassing a disabled control). `useImperativeHandle` writes the ref, which the
 * immutability lint permits.
 */
interface MutationHandle {
  mutate(edits: Partial<Preferences>): void
}

function MutationProbe({ handle }: { handle: RefObject<MutationHandle | null> }) {
  const save = usePreferencesMutation()
  useImperativeHandle(handle, () => ({ mutate: (edits) => save.mutate(edits) }), [save])
  return null
}

beforeEach(() => {
  sdk.userPreferencesGet.mockReset()
  sdk.userPreferencesPut.mockReset()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
})

afterEach(() => {
  document.body.innerHTML = ''
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('usePreferencesMutation canonical writer', () => {
  it('keeps a failed read stable when a later page subscribes, until an explicit refresh', async () => {
    sdk.userPreferencesGet.mockResolvedValue(failure(502, 'stalwart.unavailable'))
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const first = await mount(client)
    let second: Awaited<ReturnType<typeof mount>> | undefined
    try {
      await vi.waitFor(
        () => expect(client.getQueryState(USER_PREFERENCES_KEY)?.status).toBe('error'),
        WAIT,
      )
      second = await mount(client)
      expect(sdk.userPreferencesGet).toHaveBeenCalledTimes(1)
      expect(client.getQueryState(USER_PREFERENCES_KEY)?.status).toBe('error')
      expect(second.container.querySelector('button')!.disabled).toBe(true)
      sdk.userPreferencesGet.mockResolvedValue(ok(saved))
      await act(async () => client.refetchQueries({ queryKey: USER_PREFERENCES_KEY }))
      expect(sdk.userPreferencesGet).toHaveBeenCalledTimes(2)
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toEqual(saved)
    } finally {
      await act(async () => {
        first.root.unmount()
        second?.root.unmount()
      })
    }
  })

  it('keeps the control enabled and fails closed while the preferences read is pending', async () => {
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
      const cancel = vi.spyOn(client, 'cancelQueries')
      const remove = vi.spyOn(client, 'removeQueries')
      // While the authoritative read is pending the control is disabled.
      expect(container.querySelector('button')!.disabled).toBe(true)
      await clickChange(container)

      // The pending authoritative read must not be mistaken for the presentation defaults.
      expect(sdk.userPreferencesPut).not.toHaveBeenCalled()
      expect(cancel).not.toHaveBeenCalled()
      // Nothing was optimistically written, so the pending read must not be removed/dropped.
      expect(remove).not.toHaveBeenCalled()
      const query = client.getQueryCache().find({ queryKey: USER_PREFERENCES_KEY })
      expect(query).toBeDefined()
      expect(query!.state.status).toBe('pending')
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toBeUndefined()

      // The same pending read still lands as the saved document (no second GET was spawned).
      await act(async () => {
        resolveGet(ok({ ...saved }))
      })
      await vi.waitFor(
        () => expect(client.getQueryData(USER_PREFERENCES_KEY)).toEqual({ ...saved }),
        WAIT,
      )
      expect(client.getQueryCache().find({ queryKey: USER_PREFERENCES_KEY })).toBe(query)
      expect(sdk.userPreferencesGet).toHaveBeenCalledTimes(1)
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('fails closed on a failed read, then a later locale change preserves every stored field', async () => {
    sdk.userPreferencesGet.mockResolvedValue(failure(502, 'stalwart.unavailable'))
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const { container, root } = await mount(client)
    try {
      await vi.waitFor(
        () => expect(client.getQueryState(USER_PREFERENCES_KEY)?.status).toBe('error'),
        WAIT,
      )
      const remove = vi.spyOn(client, 'removeQueries')
      // A failed read keeps the control disabled: presentation defaults are not authoritative.
      expect(container.querySelector('button')!.disabled).toBe(true)
      await clickChange(container)
      expect(sdk.userPreferencesPut).not.toHaveBeenCalled()
      // A failed read must be kept as the authoritative error, not removed or seeded with defaults.
      expect(remove).not.toHaveBeenCalled()
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toBeUndefined()
      expect(client.getQueryState(USER_PREFERENCES_KEY)?.status).toBe('error')

      // The authoritative read now succeeds; the control enables and the locale change carries the
      // whole stored document.
      sdk.userPreferencesGet.mockResolvedValue(ok({ ...saved }))
      sdk.userPreferencesPut.mockImplementation(({ body }) => Promise.resolve(ok(body)))
      await act(async () => {
        await client.refetchQueries({ queryKey: USER_PREFERENCES_KEY })
      })
      await vi.waitFor(
        () => expect(client.getQueryData(USER_PREFERENCES_KEY)).toEqual({ ...saved }),
        WAIT,
      )
      await vi.waitFor(() => expect(container.querySelector('button')!.disabled).toBe(false), WAIT)
      await clickChange(container)
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      expect(sdk.userPreferencesPut).toHaveBeenCalledWith({ body: { ...saved, locale: 'ru' } })
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toEqual({ ...saved, locale: 'ru' })
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('refuses a programmatic change before the read resolves, without touching the cache', async () => {
    sdk.userPreferencesGet.mockResolvedValue(failure(502, 'stalwart.unavailable'))
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    const handle = createRef<MutationHandle>()
    function ReadAndMutate() {
      usePreferencesQuery()
      return <MutationProbe handle={handle} />
    }
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <ReadAndMutate />
        </QueryClientProvider>,
      )
    })
    try {
      await vi.waitFor(
        () => expect(client.getQueryState(USER_PREFERENCES_KEY)?.status).toBe('error'),
        WAIT,
      )
      const before = client.getQueryCache().find({ queryKey: USER_PREFERENCES_KEY })
      const cancel = vi.spyOn(client, 'cancelQueries')
      const remove = vi.spyOn(client, 'removeQueries')
      // The read is authoritative-failed; even a direct call must not write, cancel or remove it.
      await act(async () => {
        handle.current!.mutate({ locale: 'ru' })
        await Promise.resolve()
      })
      expect(sdk.userPreferencesPut).not.toHaveBeenCalled()
      expect(cancel).not.toHaveBeenCalled()
      expect(remove).not.toHaveBeenCalled()
      expect(client.getQueryData(USER_PREFERENCES_KEY)).toBeUndefined()
      expect(client.getQueryCache().find({ queryKey: USER_PREFERENCES_KEY })).toBe(before)
      expect(client.getQueryState(USER_PREFERENCES_KEY)?.status).toBe('error')
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('returns without touching the cache when no authoritative document exists', async () => {
    // No preferences consumer mounted: neither a pending read nor any cache entry exists.
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    const handle = createRef<MutationHandle>()
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <MutationProbe handle={handle} />
        </QueryClientProvider>,
      )
    })
    try {
      const cancel = vi.spyOn(client, 'cancelQueries')
      const remove = vi.spyOn(client, 'removeQueries')
      await act(async () => {
        handle.current!.mutate({ locale: 'ru' })
        await Promise.resolve()
      })
      expect(sdk.userPreferencesPut).not.toHaveBeenCalled()
      expect(cancel).not.toHaveBeenCalled()
      expect(remove).not.toHaveBeenCalled()
      expect(client.getQueryState(USER_PREFERENCES_KEY)).toBeUndefined()
      expect(sdk.userPreferencesGet).not.toHaveBeenCalled()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('leaves the confirmed cache untouched when a save fails (no optimistic write)', async () => {
    sdk.userPreferencesGet.mockResolvedValue(ok({ ...saved }))
    sdk.userPreferencesPut.mockResolvedValue(failure(502, 'stalwart.unavailable'))
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const { container, root } = await mount(client)
    try {
      await vi.waitFor(
        () => expect(client.getQueryData(USER_PREFERENCES_KEY)).toEqual({ ...saved }),
        WAIT,
      )
      await vi.waitFor(() => expect(container.querySelector('button')!.disabled).toBe(false), WAIT)
      await clickChange(container)
      await vi.waitFor(() => expect(sdk.userPreferencesPut).toHaveBeenCalledTimes(1), WAIT)
      await vi.waitFor(
        () => expect(client.getQueryData(USER_PREFERENCES_KEY)).toEqual({ ...saved }),
        WAIT,
      )
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('serializes concurrent whole-document writers so the second merges the first', async () => {
    // Two whole-document writers overlap: a deferred first save, then a programmatic second save.
    // A single serialized scope must admit only the first while it is in flight; the second waits
    // and its mutationFn reads the first writer's saved response, never the stale document.
    const deferred: Array<(value: unknown) => void> = []
    const putBodies: Array<Record<string, unknown>> = []
    sdk.userPreferencesPut.mockImplementation(({ body }) => {
      putBodies.push(body)
      return new Promise((resolve) => deferred.push(resolve))
    })
    sdk.userPreferencesGet.mockResolvedValue(ok({ ...saved }))
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
    const handle = createRef<MutationHandle>()
    function TwoWriters() {
      usePreferencesQuery()
      return <MutationProbe handle={handle} />
    }
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <TwoWriters />
        </QueryClientProvider>,
      )
    })
    try {
      await vi.waitFor(
        () => expect(client.getQueryData(USER_PREFERENCES_KEY)).toEqual({ ...saved }),
        WAIT,
      )
      await act(async () => {
        handle.current!.mutate({ locale: 'ru' })
        await Promise.resolve()
      })
      // First save is in flight (deferred).
      await vi.waitFor(() => expect(putBodies.length).toBe(1), WAIT)
      // Second writer fires a different field while the first is unresolved.
      await act(async () => {
        handle.current!.mutate({ theme: 'dark' })
        await Promise.resolve()
      })
      // Only ONE whole-document PUT may be in flight in the shared scope.
      expect(putBodies.length).toBe(1)

      // Resolve the first: the second then runs and must carry the first's confirmed document.
      await act(async () => {
        deferred[0](ok({ ...saved, locale: 'ru' }))
        await Promise.resolve()
      })
      await vi.waitFor(() => expect(putBodies.length).toBe(2), WAIT)
      // The second PUT carries the first writer's confirmed locale and every untouched stored field.
      expect(putBodies[1]).toEqual({ ...saved, locale: 'ru', theme: 'dark' })
    } finally {
      await act(async () => root.unmount())
    }
  })
})
