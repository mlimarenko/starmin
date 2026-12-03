import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { QueryClient } from '@tanstack/react-query'

const sdk = vi.hoisted(() => ({ me: vi.fn(), config: vi.fn(), logout: vi.fn() }))
vi.mock('@/api/user-generated/sdk.gen', () => sdk)

import { createClientConfig, setUserCsrfToken, setUserDataUnauthorizedHandler } from './api'
import { clearUserSession, userSessionKey, verifyUserSession } from './session'

const origin = 'https://mail.example.com'
let assign: ReturnType<typeof vi.fn>
let client: QueryClient
let verification: Promise<void> | undefined
const profile = {
  issuer: 'https://example.com',
  subject: 'test',
  username: 'test@example.com',
  name: 'Test',
  csrf_token: 'synthetic',
}

function pending<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((accept, deny) => {
    resolve = accept
    reject = deny
  })
  return { promise, resolve, reject }
}

function admitted() {
  return { data: profile, response: new Response(null, { status: 200 }) }
}
function rejected(status: number) {
  return {
    error: { code: status === 401 ? 'auth.required' : 'internal', message: 'request rejected' },
    response: new Response(null, { status }),
  }
}

async function assertMutationCsrf(present: boolean) {
  let attached = false
  vi.stubGlobal(
    'fetch',
    vi.fn(async (request: Request) => {
      attached = request.headers.has('X-Mail-CSRF-Token')
      return new Response(null, { status: 204 })
    }),
  )
  await createClientConfig({}).fetch!(`${origin}/api/v1/auth/logout`, { method: 'POST' })
  expect(attached).toBe(present)
}

beforeEach(() => {
  vi.resetAllMocks()
  assign = vi.fn()
  const location = { origin, pathname: '/mail', assign }
  vi.stubGlobal('location', location)
  vi.stubGlobal('window', { location })
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: Infinity } } })
  verification = undefined
  sdk.me.mockResolvedValue(admitted())
  setUserDataUnauthorizedHandler(() => {
    verification = verifyUserSession(client)
    return verification
  })
  setUserCsrfToken(null)
})

afterEach(() => {
  setUserDataUnauthorizedHandler(null)
  client.clear()
  setUserCsrfToken(null)
  vi.unstubAllGlobals()
})

describe('personal API local-session boundary', () => {
  it('preserves logout CSRF and does not redirect merely because native data returns 401', async () => {
    const requests: Request[] = []
    vi.stubGlobal(
      'fetch',
      vi.fn(async (request: Request) => {
        requests.push(request)
        return new Response(null, { status: requests.length === 1 ? 401 : 204 })
      }),
    )
    const transport = createClientConfig({}).fetch!
    setUserCsrfToken('synthetic')
    const denied = await transport(`${origin}/api/v1/mail/folders`)
    expect(denied.status).toBe(401)
    await verification
    await transport(`${origin}/api/v1/auth/logout`, { method: 'POST' })
    expect(requests[1].headers.has('X-Mail-CSRF-Token')).toBe(true)
    expect(assign).not.toHaveBeenCalled()
    expect(sdk.me).toHaveBeenCalledOnce()
  })

  it('forces local verification despite a cached profile and leaves the data response unchanged', async () => {
    client.setQueryData(userSessionKey, profile)
    client.setQueryData(['mail-user', 'contacts'], ['cached'])
    const original = new Response('native rejection', { status: 401 })
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => original),
    )
    const result = await createClientConfig({}).fetch!(`${origin}/api/v1/contacts`)
    expect(result).toBe(original)
    expect(await result.text()).toBe('native rejection')
    await verification
    expect(sdk.me).toHaveBeenCalledOnce()
    expect(client.getQueryData(['mail-user', 'contacts'])).toEqual(['cached'])
    expect(assign).not.toHaveBeenCalled()
    await assertMutationCsrf(true)
  })

  it('returns native 401 immediately and deduplicates concurrent local probes', async () => {
    const probe = pending<ReturnType<typeof admitted>>()
    sdk.me.mockReturnValue(probe.promise)
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(null, { status: 401 })),
    )
    const transport = createClientConfig({}).fetch!
    const responses = await Promise.all(
      ['/contacts', '/mail/folders', '/calendar/events'].map((path) =>
        transport(`${origin}/api/v1${path}`),
      ),
    )
    expect(responses.every((response) => response.status === 401)).toBe(true)
    expect(sdk.me).toHaveBeenCalledOnce()
    expect(verification).toBeDefined()
    probe.resolve(admitted())
    await verification
    expect(assign).not.toHaveBeenCalled()
  })

  it('clears only personal cache on verified local 401 and cancels late data resurrection', async () => {
    const lateData = pending<string[]>()
    let aborted = false
    const loading = client
      .fetchQuery({
        queryKey: ['mail-user', 'contacts', 'pending'],
        queryFn: ({ signal }) => {
          signal.addEventListener('abort', () => {
            aborted = true
          })
          return lateData.promise
        },
      })
      .catch(() => undefined)
    client.setQueryData(['mail-user', 'mail'], ['private'])
    client.setQueryData(['mail-user', 'preferences'], { theme: 'dark' })
    client.setQueryData(['public'], 'retained')
    setUserCsrfToken('synthetic')
    sdk.me.mockResolvedValue(rejected(401))
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(null, { status: 401 })),
    )
    const denied = await createClientConfig({}).fetch!(`${origin}/api/v1/contacts`)
    expect(denied.status).toBe(401)
    await verification
    expect(aborted).toBe(true)
    lateData.resolve(['late private data'])
    await loading
    expect(client.getQueryCache().findAll({ queryKey: ['mail-user'] })).toHaveLength(0)
    expect(client.getQueryData(['public'])).toBe('retained')
    expect(assign).toHaveBeenCalledExactlyOnceWith('/sign-in')
    await assertMutationCsrf(false)
  })

  it('cannot restore CSRF or session cache from a probe completing after successful logout cleanup', async () => {
    const lateProfile = pending<ReturnType<typeof admitted>>()
    sdk.me.mockReturnValue(lateProfile.promise)
    setUserCsrfToken('synthetic')
    const checking = verifyUserSession(client)
    await clearUserSession(client)
    lateProfile.resolve(admitted())
    await checking
    expect(client.getQueryCache().findAll({ queryKey: ['mail-user'] })).toHaveLength(0)
    expect(assign).toHaveBeenCalledExactlyOnceWith('/sign-in')
    await assertMutationCsrf(false)
  })

  it.each([403, 500, 502, 503])(
    'preserves established logout and cached data when local verification fails with %i',
    async (status) => {
      sdk.me.mockResolvedValue(rejected(status))
      client.setQueryData(['mail-user', 'contacts'], ['cached'])
      setUserCsrfToken('synthetic')
      vi.stubGlobal(
        'fetch',
        vi.fn(async () => new Response(null, { status: 401 })),
      )
      await createClientConfig({}).fetch!(`${origin}/api/v1/contacts`)
      await verification
      expect(client.getQueryData(['mail-user', 'contacts'])).toEqual(['cached'])
      expect(assign).not.toHaveBeenCalled()
      await assertMutationCsrf(true)
    },
  )

  it('consumes network probe failures without clearing established logout state', async () => {
    sdk.me.mockRejectedValue(new TypeError('fetch failed'))
    setUserCsrfToken('synthetic')
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(null, { status: 401 })),
    )
    await createClientConfig({}).fetch!(`${origin}/api/v1/contacts`)
    await verification
    expect(assign).not.toHaveBeenCalled()
    await assertMutationCsrf(true)
  })

  it('does not recurse into verification for auth-route failures', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(null, { status: 401 })),
    )
    const response = await createClientConfig({}).fetch!(`${origin}/api/v1/auth/me`)
    expect(response.status).toBe(401)
    expect(sdk.me).not.toHaveBeenCalled()
    expect(verification).toBeUndefined()
    expect(assign).not.toHaveBeenCalled()
  })

  it('does not probe or erase logout state on native 5xx or network failures', async () => {
    setUserCsrfToken('synthetic')
    const transport = createClientConfig({}).fetch!
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(null, { status: 503 })),
    )
    expect((await transport(`${origin}/api/v1/contacts`)).status).toBe(503)
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => {
        throw new TypeError('fetch failed')
      }),
    )
    await expect(transport(`${origin}/api/v1/contacts`)).rejects.toBeInstanceOf(TypeError)
    expect(sdk.me).not.toHaveBeenCalled()
    expect(assign).not.toHaveBeenCalled()
    await assertMutationCsrf(true)
  })
})
