import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import {
  ApiError,
  apiFetch,
  errorFromResponse,
  isAuthRequest,
  setCsrfToken,
  setUnauthorizedHandler,
  unwrap,
} from './client'

const OK = () =>
  new Response('{}', { status: 200, headers: { 'content-type': 'application/json' } })

describe('apiFetch', () => {
  let requests: Request[]

  beforeEach(() => {
    requests = []
    vi.stubGlobal('fetch', async (request: Request) => {
      requests.push(request)
      return OK()
    })
  })

  afterEach(() => {
    vi.unstubAllGlobals()
    setCsrfToken(null)
    setUnauthorizedHandler(null)
  })

  it('adds the CSRF header to state-changing requests', async () => {
    setCsrfToken('csrf-token')
    await apiFetch('http://localhost/api/v1/accounts', { method: 'POST' })
    expect(requests[0].headers.get('X-CSRF-Token')).toBe('csrf-token')
  })

  it('keeps the CSRF header off safe requests', async () => {
    setCsrfToken('csrf-token')
    await apiFetch('http://localhost/api/v1/accounts')
    expect(requests[0].method).toBe('GET')
    expect(requests[0].headers.get('X-CSRF-Token')).toBeNull()
  })

  it('redirects on 401 from a panel endpoint', async () => {
    const handler = vi.fn()
    setUnauthorizedHandler(handler)
    vi.stubGlobal('fetch', async () => new Response(null, { status: 401 }))

    await apiFetch('http://localhost/api/v1/accounts')

    expect(handler).toHaveBeenCalledOnce()
  })

  it('leaves the auth probes and the login call to the caller', async () => {
    const handler = vi.fn()
    setUnauthorizedHandler(handler)
    vi.stubGlobal('fetch', async () => new Response(null, { status: 401 }))

    await apiFetch('http://localhost/api/v1/auth/me')
    await apiFetch('http://localhost/api/v1/auth/login', { method: 'POST' })

    expect(handler).not.toHaveBeenCalled()
  })
})

describe('isAuthRequest', () => {
  it('recognises the auth prefix by path, not by host', () => {
    expect(isAuthRequest('http://localhost/api/v1/auth/me')).toBe(true)
    expect(isAuthRequest('/api/v1/auth/sso/start?return_to=%2F')).toBe(true)
    expect(isAuthRequest('/api/v1/accounts')).toBe(false)
  })
})

describe('errorFromResponse', () => {
  it('reads the stable code and message from the error body', async () => {
    const response = new Response(JSON.stringify({ code: 'address.taken', message: 'in use' }), {
      status: 409,
      headers: { 'content-type': 'application/json' },
    })
    await expect(errorFromResponse(response)).resolves.toMatchObject({
      name: 'ApiError',
      status: 409,
      code: 'address.taken',
      message: 'in use',
    })
  })

  it('falls back to http.<status> when the body is not an error body', async () => {
    const response = new Response('<html>', { status: 502 })
    const error = await errorFromResponse(response)
    expect(error.code).toBe('http.502')
  })
})

describe('unwrap', () => {
  it('returns the data of a successful result', async () => {
    await expect(unwrap({ data: { ok: true }, response: OK() })).resolves.toEqual({ ok: true })
  })

  it('throws the API error on a failed result', async () => {
    const response = new Response(JSON.stringify({ code: 'validation.address', message: 'bad' }), {
      status: 400,
      headers: { 'content-type': 'application/json' },
    })
    await expect(
      unwrap({ response, error: { code: 'validation.address', message: 'bad' } }),
    ).rejects.toBeInstanceOf(ApiError)
  })
})
