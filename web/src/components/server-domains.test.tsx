// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterContextProvider,
} from '@tanstack/react-router'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { ApiError } from '@/api/client'
import { I18nProvider } from '@/i18n/provider'
import { ServerDomains } from './server-domains'

const api = vi.hoisted(() => ({
  nativeDomainInventory: vi.fn(),
  nativeDomainDnsZone: vi.fn(),
  createNativeDomain: vi.fn(),
  updateNativeDomain: vi.fn(),
}))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  ...api,
}))

beforeEach(() => {
  vi.resetAllMocks()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
})
afterEach(() => vi.unstubAllGlobals())

it.each([false, true])(
  'shows domain and DKIM metadata with editing permitted: %s',
  async (canEdit) => {
    const inventory = {
      domains: [
        {
          id: 'a',
          name: 'example.com',
          description: null,
          enabled: true,
          dkim: { mode: 'automatic', rsa_key_size: 'rsa2048' },
        },
      ],
      signatures: [
        {
          id: 'b',
          domain_id: 'a',
          algorithm: 'Dkim1Ed25519Sha256',
          selector: 'mail',
          stage: 'Active',
          created_at: '2026-01-01T00:00:00Z',
          next_transition_at: null,
        },
      ],
    }
    api.nativeDomainInventory.mockResolvedValue(inventory)
    const element = document.body.appendChild(document.createElement('div'))
    const root = createRoot(element)
    const router = createRouter({ routeTree: createRootRoute(), history: createMemoryHistory() })
    const client = new QueryClient()
    const button = (label: string) =>
      element.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)
    try {
      await act(async () => {
        root.render(
          <QueryClientProvider client={client}>
            <RouterContextProvider router={router}>
              <I18nProvider>
                <ServerDomains canEdit={canEdit} />
              </I18nProvider>
            </RouterContextProvider>
          </QueryClientProvider>,
        )
      })
      await act(async () =>
        vi.waitFor(() => expect(element.textContent).toContain('Dkim1Ed25519Sha256')),
      )
      expect(element.textContent).toContain('example.com')
      expect(element.textContent).toContain('mail')
      expect(element.textContent).toContain('RSA 2048')
      expect(Boolean(button('Edit example.com'))).toBe(canEdit)
      expect(button('DNS zone for example.com')).not.toBeNull()
      expect(api.updateNativeDomain).not.toHaveBeenCalled()
      if (!canEdit) {
        const zoneFile = 'example.com. IN TXT "v=spf1 mx -all"\n'
        api.nativeDomainDnsZone
          .mockRejectedValueOnce(new ApiError(502, 'internal', 'source unavailable'))
          .mockResolvedValueOnce({ name: 'example.com', zone_file: zoneFile })
        await act(async () => button('DNS zone for example.com')!.click())
        const dialog = document.querySelector('[role="dialog"]')!
        const retry = () =>
          [...dialog.querySelectorAll('button')].find((action) => action.textContent === 'Retry')
        await act(async () => vi.waitFor(() => expect(retry()).toBeDefined()))
        expect(dialog.querySelector('textarea')).toBeNull()
        await act(async () => retry()!.click())
        const zoneText = () => dialog.querySelector<HTMLTextAreaElement>('textarea')
        await act(async () => vi.waitFor(() => expect(zoneText()?.value).toBe(zoneFile)))
        expect(zoneText()?.readOnly).toBe(true)
        expect(api.nativeDomainDnsZone.mock.calls.map(([id]) => id)).toEqual(['a', 'a'])
        expect(api.createNativeDomain).not.toHaveBeenCalled()
        expect(api.updateNativeDomain).not.toHaveBeenCalled()
      } else {
        await act(async () => button('Edit example.com')!.click())
        const dialog = document.querySelector('[role="dialog"]')!
        const submit = dialog.querySelector<HTMLButtonElement>('button[type="submit"]')!
        expect(submit.disabled).toBe(true)
        const field = dialog.querySelector('textarea')!
        const setValue = Object.getOwnPropertyDescriptor(
          HTMLTextAreaElement.prototype,
          'value',
        )!.set!
        await act(async () => {
          setValue.call(field, 'Possibly saved')
          field.dispatchEvent(new Event('input', { bubbles: true }))
        })
        api.updateNativeDomain.mockRejectedValueOnce(new ApiError(0, 'network', 'connection lost'))
        await act(async () => submit.click())
        await act(async () =>
          vi.waitFor(() => expect(dialog.querySelector('button[type="submit"]')).toBeNull()),
        )
        expect(api.updateNativeDomain).toHaveBeenCalledExactlyOnceWith('a', {
          name: 'example.com',
          description: 'Possibly saved',
        })
        let resolveRead!: (value: typeof inventory) => void
        api.nativeDomainInventory.mockImplementationOnce(
          () =>
            new Promise((resolve) => {
              resolveRead = resolve
            }),
        )
        const reread = [...dialog.querySelectorAll('button')].find(
          (action) => action.textContent === 'Re-read stored settings',
        )!
        await act(async () => reread.click())
        expect(button('Edit example.com')!.disabled).toBe(true)
        await act(async () => resolveRead(inventory))
        await act(async () =>
          vi.waitFor(() => expect(button('Edit example.com')!.disabled).toBe(false)),
        )
      }
    } finally {
      await act(async () => root.unmount())
      client.clear()
      element.remove()
    }
  },
)
