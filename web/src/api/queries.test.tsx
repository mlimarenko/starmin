// @vitest-environment jsdom
import { act, useEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import {
  defaultScheduler,
  notifyManager,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const api = vi.hoisted(() => ({ bulkAccounts: vi.fn(), deleteAccount: vi.fn() }))
vi.mock('@/api/endpoints', async (original) => ({
  ...(await original<typeof import('@/api/endpoints')>()),
  bulkAccounts: api.bulkAccounts,
  deleteAccount: api.deleteAccount,
}))

import { useBulkAccountDeleteMutation, useBulkAccountMutation } from './queries'

let current: ReturnType<typeof useBulkAccountMutation>
let currentDelete: ReturnType<typeof useBulkAccountDeleteMutation>
let root: Root
let container: HTMLDivElement

function Harness() {
  const mutation = useBulkAccountMutation()
  const deletion = useBulkAccountDeleteMutation()
  useEffect(() => {
    current = mutation
  }, [mutation])
  useEffect(() => {
    currentDelete = deletion
  }, [deletion])
  return null
}

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  notifyManager.setScheduler(defaultScheduler)
  container.remove()
  vi.unstubAllGlobals()
  api.bulkAccounts.mockReset()
  api.deleteAccount.mockReset()
})

describe('useBulkAccountDeleteMutation', () => {
  it('serializes deletion so shared mailing-list cleanup cannot restore a deleted member', async () => {
    const queryClient = client(3)
    const invalidate = vi.spyOn(queryClient, 'invalidateQueries')
    await mount(queryClient)
    const targets = [
      { id: 'a', email: 'alice@example.com' },
      { id: 'b', email: 'bob@example.com' },
    ]
    let recipients = new Set(targets.map((target) => target.email))
    let active = 0
    let maximumActive = 0
    // The single-delete route reads recipients, then replaces the whole set.
    api.deleteAccount.mockImplementation(async (_id: string, email: string) => {
      active++
      maximumActive = Math.max(maximumActive, active)
      const snapshot = new Set(recipients)
      await Promise.resolve()
      snapshot.delete(email)
      recipients = snapshot
      active--
    })

    await act(async () => {
      await currentDelete.mutateAsync(targets)
    })

    expect([...recipients]).toEqual([])
    expect(maximumActive).toBe(1)
    expect(api.deleteAccount.mock.calls).toEqual([
      ['a', 'alice@example.com'],
      ['b', 'bob@example.com'],
    ])
    expect(currentDelete.data?.results).toMatchObject([
      { id: 'a', email: 'alice@example.com', outcome: 'ok' },
      { id: 'b', email: 'bob@example.com', outcome: 'ok' },
    ])
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['accounts'] })
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['lists'] })
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['audit'] })
  })
})

async function mount(client: QueryClient) {
  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <Harness />
      </QueryClientProvider>,
    )
  })
}

function client(defaultRetry: number) {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: defaultRetry, retryDelay: 0 },
    },
  })
}

describe('useBulkAccountMutation', () => {
  it('does not auto-retry a failed bulk request and still refreshes on settle', async () => {
    const queryClient = client(3)
    const invalidate = vi.spyOn(queryClient, 'invalidateQueries')
    await mount(queryClient)
    api.bulkAccounts.mockRejectedValue(new Error('network down'))

    await act(async () => {
      current.mutate({ action: { type: 'lock', locked: true }, ids: ['a'] })
      await vi.waitFor(() => expect(current.isError).toBe(true))
    })

    expect(api.bulkAccounts).toHaveBeenCalledTimes(1)
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['accounts'] })
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['audit'] })
  })

  it('refreshes and passes through a summary with uncertain outcomes', async () => {
    const queryClient = client(3)
    const invalidate = vi.spyOn(queryClient, 'invalidateQueries')
    await mount(queryClient)
    const summary = {
      succeeded: 1,
      failed: 1,
      results: [
        { id: 'a', outcome: 'ok' as const },
        { id: 'b', outcome: 'error' as const, code: 'bulk.not_attempted' },
      ],
      failedIds: ['b'],
      succeededIds: ['a'],
    }
    api.bulkAccounts.mockResolvedValue(summary)

    await act(async () => {
      current.mutate({ action: { type: 'lock', locked: true }, ids: ['a', 'b'] })
      await vi.waitFor(() => expect(current.isSuccess).toBe(true))
    })

    expect(current.data).toEqual(summary)
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['accounts'] })
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['audit'] })
  })
})
