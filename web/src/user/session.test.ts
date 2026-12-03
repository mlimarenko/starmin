import { beforeEach, describe, expect, it, vi } from 'vitest'

const sdk = vi.hoisted(() => ({ me: vi.fn(), config: vi.fn(), logout: vi.fn() }))
const runtime = vi.hoisted(() => ({ setUserCsrfToken: vi.fn() }))
vi.mock('@/api/user-generated/sdk.gen', () => sdk)
vi.mock('./api', () => runtime)

import { ApiError } from '@/api/client'

import { loadUserSession, userAuthConfigQuery, userSessionKey } from './session'

const session = {
  issuer: 'https://example.com',
  subject: 'test',
  username: 'test',
  name: 'Test',
  csrf_token: 'synthetic',
}

function ok(data: unknown) {
  return { data, response: { ok: true, status: 200 } }
}

describe('mail-user session isolation', () => {
  beforeEach(() => {
    vi.resetAllMocks()
  })

  it('hydrates the local login snapshot and in-memory CSRF through the user SDK', async () => {
    sdk.me.mockResolvedValue(ok(session))
    expect(await loadUserSession()).toEqual(session)
    expect(sdk.me).toHaveBeenCalledOnce()
    expect(runtime.setUserCsrfToken).toHaveBeenCalledExactlyOnceWith('synthetic')
    expect(userSessionKey).toEqual(['mail-user', 'session'])
  })

  it('erases the in-memory user CSRF on a definitive unauthorized session', async () => {
    sdk.me.mockResolvedValue({
      response: { ok: false, status: 401, statusText: 'Unauthorized' },
      error: { code: 'session.unauthorized', message: 'sign in again' },
    })
    await expect(loadUserSession()).rejects.toMatchObject({ status: 401 })
    expect(runtime.setUserCsrfToken).toHaveBeenCalledExactlyOnceWith(null)
  })

  it('preserves established CSRF on a forbidden local-session probe (403)', async () => {
    // A non-401 probe failure, such as an origin-boundary rejection, is not invalid-session proof.
    sdk.me.mockResolvedValue({
      response: { ok: false, status: 403, statusText: 'Forbidden' },
      error: { code: 'auth.forbidden', message: 'not allowed' },
    })
    const failure = (await loadUserSession().catch((error: unknown) => error)) as ApiError
    expect(failure).toBeInstanceOf(ApiError)
    expect(failure.status).toBe(403)
    expect(failure.code).toBe('auth.forbidden')
    expect(runtime.setUserCsrfToken).not.toHaveBeenCalled()
  })

  it('keeps established CSRF through a recoverable local-session service failure', async () => {
    sdk.me.mockResolvedValue({
      response: { ok: false, status: 502, statusText: 'Bad Gateway' },
      error: { code: 'internal', message: 'session service unavailable' },
    })
    const failure = await loadUserSession().catch((error: unknown) => error)
    expect(failure).toBeInstanceOf(ApiError)
    expect((failure as ApiError).status).toBe(502)
    expect(runtime.setUserCsrfToken).not.toHaveBeenCalled()
  })

  it('keeps an established CSRF through a network failure without a response', async () => {
    sdk.me.mockRejectedValue(new TypeError('fetch failed'))
    await expect(loadUserSession()).rejects.toBeInstanceOf(TypeError)
    expect(runtime.setUserCsrfToken).not.toHaveBeenCalled()
  })

  it('configuration uses the user SDK and does not retry a failed issuer', async () => {
    sdk.config.mockResolvedValue(ok({ configured: false }))
    expect(await userAuthConfigQuery.queryFn()).toEqual({ configured: false })
    expect(sdk.config).toHaveBeenCalledOnce()
    expect(userAuthConfigQuery.retry).toBe(false)
  })
})
