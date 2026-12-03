import { afterEach, describe, expect, it, vi } from 'vitest'

import { setCsrfToken } from './client'
import { uploadBrandingFavicon } from './endpoints'
import { client } from './generated/client.gen'

afterEach(() => {
  client.setConfig({ baseUrl: '' })
  setCsrfToken(null)
  vi.unstubAllGlobals()
})

describe('generated binary favicon upload', () => {
  it.each(['image/png', 'image/x-icon'])('sends original %s bytes, not JSON', async (mime) => {
    client.setConfig({ baseUrl: 'https://example.com' })
    setCsrfToken('test-csrf')
    const bytes = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10, 0, 255])
    let captured: Request | undefined
    vi.stubGlobal(
      'fetch',
      vi.fn(async (request: Request) => {
        captured = request.clone()
        return new Response('{}', { status: 200, headers: { 'Content-Type': 'application/json' } })
      }),
    )
    await uploadBrandingFavicon(new File([bytes], 'icon', { type: mime }))
    expect(captured?.url).toBe('https://example.com/api/v1/branding/favicon')
    expect(captured?.headers.get('Content-Type')).toBe(mime)
    expect(captured?.headers.get('X-CSRF-Token')).toBe('test-csrf')
    expect(new Uint8Array(await captured!.arrayBuffer())).toEqual(bytes)
  })
})
