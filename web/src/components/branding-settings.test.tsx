// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  defaultScheduler,
  notifyManager,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { BrandingDocument, BrandingSettings } from '@/api/endpoints'
import { brandingQuery } from '@/api/queries'
import { I18nProvider } from '@/i18n/provider'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { BrandLogo, BrandingProvider } from './branding-provider'
import { BrandingSettingsForm } from './branding-settings'

const api = vi.hoisted(() => ({
  branding: vi.fn(),
  save: vi.fn(),
  reset: vi.fn(),
  upload: vi.fn(),
  clear: vi.fn(),
}))
vi.mock('sonner', () => ({ toast: { success: vi.fn() } }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  branding: api.branding,
  saveBranding: api.save,
  resetBranding: api.reset,
  uploadBrandingFavicon: api.upload,
  clearBrandingFavicon: api.clear,
}))

const settings: BrandingSettings = {
  product_name: 'Example Mail',
  logo_text: 'Example',
  light_primary: '#4f46e5',
  light_accent: '#0d9488',
  dark_primary: '#818cf8',
  dark_accent: '#2dd4bf',
}
const documentBrand: BrandingDocument = {
  product_name: settings.product_name,
  logo_text: settings.logo_text,
  light: { primary: settings.light_primary, accent: settings.light_accent },
  dark: { primary: settings.dark_primary, accent: settings.dark_accent },
  favicon_version: null,
}
const view = { settings, defaults: { ...settings, product_name: 'Starmin', logo_text: 'Starmin' } }

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  Object.values(api).forEach((mock) => mock.mockReset())
  api.branding.mockResolvedValue(documentBrand)
  api.save.mockResolvedValue(view)
  api.reset.mockResolvedValue({ settings: view.defaults, defaults: view.defaults })
  api.upload.mockResolvedValue(view)
  api.clear.mockResolvedValue(view)
})
afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.replaceChildren()
  localStorage.clear()
  vi.unstubAllGlobals()
  document.querySelector('link[rel="icon"]')?.remove()
  document.title = ''
})

async function mount(children: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  client.setQueryData(brandingQuery.queryKey, documentBrand)
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider>
          <BrandingProvider>{children}</BrandingProvider>
        </I18nProvider>
      </QueryClientProvider>,
    ),
  )
  return {
    client,
    container,
    cleanup: async () => {
      await act(async () => root.unmount())
      client.clear()
    },
  }
}

describe('branding form and global application', () => {
  it('applies public title, logo, both palettes and updated favicon without authentication', async () => {
    const rendered = await mount(<BrandLogo />)
    try {
      expect(document.title).toBe('Example Mail')
      expect(rendered.container.textContent).toContain('Example')
      expect(document.querySelector('link[rel="icon"]')?.getAttribute('href')).toBe('/favicon.svg')
      expect(rendered.container.querySelector('style')?.textContent).toContain('.dark{')
      await act(async () =>
        rendered.client.setQueryData(brandingQuery.queryKey, {
          ...documentBrand,
          product_name: 'Different Panel',
          favicon_version: 'abc123',
        }),
      )
      expect(document.title).toBe('Different Panel')
      expect(document.querySelector('link[rel="icon"]')?.getAttribute('href')).toBe(
        '/api/v1/branding/favicon?v=abc123',
      )
      expect(rendered.container.querySelector('img')?.getAttribute('src')).toBe(
        '/api/v1/branding/favicon?v=abc123',
      )
    } finally {
      await rendered.cleanup()
    }
  })
  it('previews unsaved names and submits only the canonical settings shape', async () => {
    const rendered = await mount(<BrandingSettingsForm view={view} />)
    try {
      const input = rendered.container.querySelector<HTMLInputElement>('#branding-logo_text')!
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
          input,
          'Support Mail',
        )
        input.dispatchEvent(new Event('input', { bubbles: true }))
      })
      expect(rendered.container.textContent).toContain('Support Mail')
      expect(document.title).toBe('Example Mail')
      expect(api.save).not.toHaveBeenCalled()
      await act(async () =>
        rendered.container
          .querySelector('form')!
          .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })),
      )
      expect(api.save).toHaveBeenCalledWith(
        { ...settings, logo_text: 'Support Mail' },
        expect.anything(),
      )
      expect(api.upload).not.toHaveBeenCalled()
    } finally {
      await rendered.cleanup()
    }
  })
  it('does not reset until confirmed and cancellation preserves settings', async () => {
    const rendered = await mount(<BrandingSettingsForm view={view} />)
    try {
      const reset = [...rendered.container.querySelectorAll('button')].find(
        (button) => button.textContent === 'Restore Starmin defaults',
      )!
      await act(async () => reset.click())
      expect(api.reset).not.toHaveBeenCalled()
      const dialog = document.querySelector('[role="alertdialog"]')!
      const cancel = [...dialog.querySelectorAll('button')].find(
        (button) => button.textContent === 'Cancel',
      )!
      await act(async () => cancel.click())
      expect(api.reset).not.toHaveBeenCalled()
      expect(rendered.container.querySelector<HTMLInputElement>('#branding-logo_text')?.value).toBe(
        'Example',
      )
    } finally {
      await rendered.cleanup()
    }
  })
})
