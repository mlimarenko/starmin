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
import { I18nProvider } from '@/i18n/provider'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { ServerBlockedIps } from './server-blocked-ips'

const api = vi.hoisted(() => ({
  blockedIps: vi.fn(),
  unblockIp: vi.fn(),
  runServerAction: vi.fn(),
}))
vi.mock('@/api/endpoints', () => ({
  ...api,
  accountFacets: vi.fn(),
  listFacets: vi.fn(),
  queueFacets: vi.fn(),
  auditFacets: vi.fn(),
  nativeGroupFacets: vi.fn(),
  nativeResourceFacets: vi.fn(),
  nativeRoleFacets: vi.fn(),
  nativeOAuthClientFacets: vi.fn(),
}))
const entry = {
  id: 'fixture',
  address: '192.0.2.21',
  reason: 'manual',
  created_at: '2026-01-01T00:00:00Z',
  expires_at: null,
}

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('scrollTo', vi.fn())
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  api.blockedIps.mockReset().mockResolvedValue({ items: [entry] })
  api.unblockIp.mockReset().mockResolvedValue({ id: entry.id, unblocked: true })
  api.runServerAction
    .mockReset()
    .mockResolvedValue({ action: 'reload-blocked-ips', acknowledged: true })
})
afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.unstubAllGlobals()
})

async function mount(canUnblock = true) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  const root = createRoot(document.body.appendChild(document.createElement('div')))
  const route = createRootRoute({ component: () => <ServerBlockedIps canUnblock={canUnblock} /> })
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

function button(label: string, parent: ParentNode = document): HTMLButtonElement {
  const found = [...parent.querySelectorAll<HTMLButtonElement>('button')].find(
    (item) => item.textContent?.trim() === label,
  )
  if (!found) throw new Error('Missing button: ' + label)
  return found
}
async function click(label: string, parent: ParentNode = document) {
  await act(async () => button(label, parent).click())
}
async function typeAddress(address: string) {
  await act(async () => {
    const input = document.getElementById('unblock-address') as HTMLInputElement
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, address)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('native IP blocks', () => {
  it('shows native fields and no-expiry without inferring an account identity', async () => {
    const cleanup = await mount(false)
    try {
      expect(document.body.textContent).toContain(entry.address)
      expect(document.body.textContent).toContain('No expiry')
      expect(document.body.textContent).toContain('Not expired')
      expect(
        [...document.querySelectorAll('button')].some((item) => item.textContent === 'Unblock'),
      ).toBe(false)
      expect(api.unblockIp).not.toHaveBeenCalled()
    } finally {
      await cleanup()
    }
  })

  it('requires the exact address and sends the viewed snapshot only after confirmation', async () => {
    const cleanup = await mount()
    try {
      await click('Unblock')
      const dialog = document.querySelector('[role="alertdialog"]')!
      expect(dialog.querySelector('h2')?.textContent).toBe('Unblock ' + entry.address)
      expect(document.body.textContent).not.toContain('{at}')
      expect(button('Unblock', dialog).disabled).toBe(true)
      await typeAddress(entry.address + ' ')
      expect(button('Unblock', dialog).disabled).toBe(true)
      await typeAddress(entry.address)
      await click('Unblock', dialog)
      expect(api.unblockIp).toHaveBeenCalledExactlyOnceWith(entry.id, {
        confirm_address: entry.address,
        expected: entry,
      })
      expect(document.body.textContent).toContain('unblocked. Rules updated.')
      expect(document.querySelector('[role="status"]')?.textContent).toContain(entry.address)
    } finally {
      await cleanup()
    }
  })

  it('does not mutate when confirmation is canceled', async () => {
    const cleanup = await mount()
    try {
      await click('Unblock')
      await click('Cancel')
      expect(api.unblockIp).not.toHaveBeenCalled()
    } finally {
      await cleanup()
    }
  })

  it('does not replay an uncertain removal and keeps recovery after a fresh read', async () => {
    api.unblockIp.mockRejectedValue(new ApiError(502, 'unknown', 'PRIVATE UPSTREAM DETAIL'))
    const cleanup = await mount()
    try {
      await click('Unblock')
      await typeAddress(entry.address)
      await click('Unblock', document.querySelector('[role="alertdialog"]')!)
      expect(api.unblockIp).toHaveBeenCalledTimes(1)
      expect(button('Unblock').disabled).toBe(true)
      expect(document.body.textContent).not.toContain('PRIVATE UPSTREAM DETAIL')
      const reloadButton = [...document.querySelectorAll<HTMLButtonElement>('button')].find(
        (item) => item.textContent?.includes('Reload blocked IPs'),
      )!
      expect(reloadButton.disabled).toBe(true)
      await click('Refresh')
      expect(button('Unblock').disabled).toBe(false)
      expect(document.body.textContent).toContain('Could not confirm the unblock')
      await act(async () => reloadButton.click())
      await click('Confirm', document.querySelector('[role="alertdialog"]')!)
      expect(api.runServerAction).toHaveBeenCalledExactlyOnceWith('reload-blocked-ips')
      expect(api.unblockIp).toHaveBeenCalledTimes(1)
    } finally {
      await cleanup()
    }
  })

  it('rejects a second submission while the first request is pending', async () => {
    let finish!: (value: unknown) => void
    api.unblockIp.mockReturnValue(
      new Promise((resolve) => {
        finish = resolve
      }),
    )
    const cleanup = await mount()
    try {
      await click('Unblock')
      await typeAddress(entry.address)
      const submit = button('Unblock', document.querySelector('[role="alertdialog"]')!)
      await act(async () => {
        submit.click()
        submit.click()
      })
      expect(api.unblockIp).toHaveBeenCalledTimes(1)
      await act(async () => finish({ id: entry.id, unblocked: true }))
    } finally {
      await cleanup()
    }
  })
})
