import { readFileSync, statSync } from 'node:fs'
import {
  expect,
  test as base,
  type Page,
  type Request as BrowserRequest,
  type Response as BrowserResponse,
} from '@playwright/test'
import { createClient } from '../src/api/user-generated/client'
import * as sdk from '../src/api/user-generated/sdk.gen'
import { NativeAuthDiagnostics } from './native-auth-diagnostics'

export interface NativeUser {
  login: string
  email: string
  passwordFile: string
  nativeOwnBearerFile: string
  accountId: string
  mailboxIds: Record<string, string>
  messageId: string
  contactId: string
  calendarId: string
  eventId: string
  invitationId: string
}
export interface NativeContext {
  origins: { user: string; admin: string; native: string; sink: string }
  caFile: string
  users: NativeUser[]
  clientId: string
  seedDate: string
  localAdmin: { username: string; passwordFile: string }
}

export function privateFile(path: string): string {
  const stat = statSync(path)
  if (!stat.isFile() || (stat.mode & 0o777) !== 0o600) {
    throw new Error('Native credential files must be regular files with mode 0600')
  }
  return readFileSync(path, 'utf8').trim()
}

/** Opaque grants are allowed; Basic credential pairs and header whitespace are not bearer tokens. */
export function validateNativeBearer(token: string): string {
  if (!token || /[:\s]/.test(token))
    throw new Error('Native bearer file must contain an OAuth access token, not raw credentials')
  return token
}

export function nativeContext(): NativeContext {
  const path = process.env.STARMIN_NATIVE_CONTEXT_FILE
  if (!path)
    throw new Error('STARMIN_NATIVE_CONTEXT_FILE is required; native acceptance never skips')
  let value: unknown
  try {
    value = JSON.parse(privateFile(path))
  } catch {
    throw new Error('Native context must be a private valid JSON document')
  }
  if (!value || typeof value !== 'object') throw new Error('Invalid native context')
  const context = value as NativeContext
  for (const key of ['user', 'admin', 'native', 'sink'] as const) {
    let url: URL
    try {
      url = new URL(context.origins?.[key])
    } catch {
      throw new Error('Invalid native fixture origin')
    }
    if (
      !(key === 'sink'
        ? url.hostname === 'sink'
        : /^(?:[a-z0-9-]+\.)+example\.(?:com|org)$/.test(url.hostname)) ||
      (url.protocol !== 'https:' && !(key === 'sink' && url.protocol === 'http:')) ||
      url.origin !== context.origins[key]
    )
      throw new Error('Native fixture requires reserved in-network origins and verified HTTPS')
  }
  if (new Set(Object.values(context.origins).map((origin) => new URL(origin).hostname)).size !== 4)
    throw new Error('Fixture origins must differ')
  if (!context.caFile || !context.clientId || !/^\d{4}-\d{2}-\d{2}$/.test(context.seedDate)) {
    throw new Error('Native context requires caFile, clientId and seedDate')
  }
  if (!Array.isArray(context.users) || context.users.length !== 2)
    throw new Error('Two native users required')
  for (const user of context.users) {
    for (const key of [
      'login',
      'email',
      'passwordFile',
      'nativeOwnBearerFile',
      'accountId',
      'messageId',
      'contactId',
      'calendarId',
      'eventId',
      'invitationId',
    ] as const) {
      if (typeof user[key] !== 'string' || !user[key])
        throw new Error(`Native user requires ${key}`)
    }
    if (!user.mailboxIds?.inbox || !user.mailboxIds.sent)
      throw new Error('Native inbox and sent IDs required')
    if (!/^[^@\s]+@(?:[a-z0-9-]+\.)*example\.(?:com|org)$/.test(user.email))
      throw new Error('Native users must use reserved fixture email domains')
    if (/[:\s]/.test(user.login))
      throw new Error('Native login must be a principal name without credential separators')
    validateNativeBearer(privateFile(user.nativeOwnBearerFile))
  }
  if (context.users[0].accountId === context.users[1].accountId)
    throw new Error('Native accounts must differ')
  if (context.users[0].login === context.users[1].login)
    throw new Error('Native principal logins must differ')
  if (
    context.localAdmin?.username !== 'fixture-local-admin' ||
    typeof context.localAdmin.passwordFile !== 'string' ||
    !context.localAdmin.passwordFile
  )
    throw new Error('Native context requires the fixture local administrator')
  if (!privateFile(context.localAdmin.passwordFile))
    throw new Error('Native administrator credential must not be empty')
  return context
}

/** Playwright's request context shares the real browser cookie jar; it never seeds sessions. */
export function personalClient(page: Page, csrf?: string) {
  return createClient({
    baseUrl: nativeContext().origins.user,
    headers: csrf ? { 'X-Mail-CSRF-Token': csrf, Origin: nativeContext().origins.user } : {},
    fetch: async (input, init) => {
      const request = new Request(input, init)
      const response = await page.context().request.fetch(request.url, {
        method: request.method,
        headers: Object.fromEntries(request.headers),
        data: request.body ? await request.text() : undefined,
        failOnStatusCode: false,
        maxRedirects: 0,
        timeout: 15_000,
      })
      return new Response(
        response.status() === 204 ? null : new Uint8Array(await response.body()),
        {
          status: response.status(),
          headers: response.headers(),
        },
      )
    },
  })
}

export async function login(page: Page, index = 0) {
  const context = nativeContext()
  const user = context.users[index]
  let startObserved = false
  let callbackObserved = false
  let authorizationState = ''
  const diagnostics = new NativeAuthDiagnostics(context.origins)
  const observeRequest = (request: BrowserRequest) => {
    const url = new URL(request.url())
    if (url.origin === context.origins.user && url.pathname === '/api/v1/auth/sso/start')
      startObserved = true
    if (url.origin === context.origins.user && url.pathname === '/api/v1/auth/sso/callback') {
      callbackObserved =
        url.protocol === 'https:' &&
        Boolean(url.searchParams.get('code')) &&
        url.searchParams.get('state') === authorizationState &&
        url.searchParams.get('iss') === context.origins.native
    }
  }
  const observeResponse = (response: BrowserResponse) => {
    diagnostics.observe(response.url(), response.status(), response.headers().location)
  }
  page.on('request', observeRequest)
  page.on('response', observeResponse)
  // Never retain native login screenshots, traces or Playwright's credential-bearing errors.
  try {
    diagnostics.stage('sign-in')
    await page.goto('/sign-in')
    diagnostics.stage('start')
    await page.locator('a[href="/api/v1/auth/sso/start"]').click()
    diagnostics.stage('native-login')
    await expect
      .poll(() => {
        const url = new URL(page.url())
        return url.origin === context.origins.native && url.pathname === '/login'
      })
      .toBe(true)
    diagnostics.stage('authorization')
    const authorization = new URL(page.url()).searchParams
    authorizationState = authorization.get('state') ?? ''
    expect(authorization.get('client_id') === context.clientId).toBe(true)
    expect(
      authorization.get('redirect_uri') === `${context.origins.user}/api/v1/auth/sso/callback`,
    ).toBe(true)
    expect(authorization.get('code_challenge_method') === 'S256').toBe(true)
    expect(/^[A-Za-z0-9_-]{43}$/.test(authorization.get('code_challenge') ?? '')).toBe(true)
    expect(Boolean(authorizationState && authorization.get('nonce'))).toBe(true)
    diagnostics.stage('credentials')
    await page.locator('#username').fill(user.login)
    await page.locator('#password').fill(privateFile(user.passwordFile))
    await page.locator('#submit-btn').click()
    diagnostics.stage('callback')
    await expect
      .poll(() => {
        const url = new URL(page.url())
        return (
          url.origin === context.origins.user &&
          !url.search &&
          !url.pathname.startsWith('/api/') &&
          url.pathname !== '/sign-in'
        )
      })
      .toBe(true)
    diagnostics.stage('binding')
    expect(startObserved && callbackObserved).toBe(true)
  } catch {
    diagnostics.location(page.url())
    await page.close()
    throw new Error(diagnostics.failureMessage())
  } finally {
    page.off('request', observeRequest)
    page.off('response', observeResponse)
  }
  const result = await sdk.me({ client: personalClient(page) })
  expect(result.response?.status, 'real callback must establish personal session').toBe(200)
  if (!result.data) throw new Error('Personal session DTO missing')
  expect(result.data.username).toBe(user.email)
  const cookies = await page.context().cookies(context.origins.user)
  expect(
    cookies.some(
      (cookie) =>
        cookie.name === '__Host-starmin_mail_session' &&
        cookie.secure &&
        cookie.httpOnly &&
        cookie.path === '/',
    ),
  ).toBe(true)
  expect(cookies.some((cookie) => cookie.name.startsWith('__Host-starmin_mail_sso_'))).toBe(false)
  return { user, me: result.data, client: personalClient(page, result.data.csrf_token) }
}

export const test = base.extend<{ session: Awaited<ReturnType<typeof login>> }>({
  baseURL: async ({ browserName }, provide) => {
    if (browserName !== 'chromium') throw new Error('Native fixture CA trust requires Chromium')
    await provide(nativeContext().origins.user)
  },
  session: async ({ page }, provide) => {
    await provide(await login(page))
  },
})
export { expect, sdk }
