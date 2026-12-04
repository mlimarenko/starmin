// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  QueryClient,
  QueryClientProvider,
  notifyManager,
  defaultScheduler,
} from '@tanstack/react-query'
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from '@tanstack/react-router'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { ApiError } from '@/api/client'
import type { ClusterView } from '@/api/endpoints'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { ServerCluster } from './server-cluster'

const api = vi.hoisted(() => ({ serverCluster: vi.fn() }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  ...api,
}))

const leases: ClusterView = {
  nodes: [
    {
      nodeId: 1,
      hostname: 'node.example.org',
      lastRenewal: '2026-01-01T00:00:00Z',
      status: 'active',
    },
    {
      nodeId: 2,
      hostname: 'spare.example.org',
      lastRenewal: '2025-12-31T23:00:00Z',
      status: 'stale',
    },
  ],
}

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('scrollTo', vi.fn())
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  api.serverCluster.mockReset().mockResolvedValue(leases)
})
afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.unstubAllGlobals()
})

async function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const root = createRoot(document.body.appendChild(document.createElement('div')))
  const route = createRootRoute({ component: () => <ServerCluster /> })
  const router = createRouter({
    routeTree: route,
    history: createMemoryHistory({ initialEntries: ['/'] }),
  })
  await act(async () => {
    await router.load()
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider>
          <RouterProvider router={router} />
        </I18nProvider>
      </QueryClientProvider>,
    )
  })
  return async () => {
    await act(async () => root.unmount())
    client.clear()
  }
}

describe('cluster node leases', () => {
  it('shows the four recorded fields without claiming live reachability', async () => {
    const cleanup = await mount()
    try {
      const text = document.body.textContent ?? ''
      expect(text).toContain('node.example.org')
      expect(text).toContain('2026')
      expect(text).toContain('Active')
      expect(text).toContain('Stale')
      expect(text).toContain('do not prove')
      expect(text).not.toContain('No cluster node leases recorded.')
    } finally {
      await cleanup()
    }
  })

  it('shows the empty state only for a successful empty inventory', async () => {
    api.serverCluster.mockResolvedValue({ nodes: [] })
    const cleanup = await mount()
    try {
      expect(document.body.textContent).toContain('No cluster node leases recorded.')
    } finally {
      await cleanup()
    }
  })

  it('shows an error instead of an empty inventory when the read fails', async () => {
    api.serverCluster.mockRejectedValue(
      new ApiError(502, 'stalwart.unavailable', 'upstream failed'),
    )
    const cleanup = await mount()
    try {
      expect(document.body.textContent).not.toContain('No cluster node leases recorded.')
      expect(document.body.querySelector('[role="alert"]')).not.toBeNull()
    } finally {
      await cleanup()
    }
  })
})
