import { test as base, expect, type Page } from '@playwright/test'
import { nativeContext, privateFile, validateNativeBearer, type NativeUser } from './native-context'
import en from '../src/i18n/en.json' with { type: 'json' }
import ru from '../src/i18n/ru.json' with { type: 'json' }
import type { Language } from '../src/i18n'

export function adminErrorText(language: Language, code: string) {
  const messages: Record<string, string> = { en, ru }[language].errors
  if (!Object.hasOwn(messages, code)) throw new Error('Missing acceptance error translation')
  return messages[code]
}

/** Acceptance requires a real locale entry; unlike production, missing keys cannot fall back. */
export function adminText(
  language: Language,
  key: string,
  params: Record<string, string | number> = {},
) {
  let value: unknown = { en, ru }[language]
  for (const part of key.split('.')) {
    if (!value || typeof value !== 'object') throw new Error(`Missing acceptance label: ${key}`)
    value = (value as Record<string, unknown>)[part]
  }
  if (typeof value !== 'string') throw new Error(`Missing acceptance label: ${key}`)
  return value.replace(/\{\{(\w+)\}\}/g, (_, name: string) => {
    if (!Object.hasOwn(params, name)) throw new Error(`Missing acceptance label parameter: ${name}`)
    return String(params[name])
  })
}

/** Strip credential-bearing Playwright errors before they reach the list reporter. */
export async function adminCredentialStep(
  page: Pick<Page, 'close'>,
  operation: () => Promise<void>,
) {
  try {
    await operation()
  } catch {
    await page.close().catch(() => undefined)
    throw new Error('Native administrator credential operation failed; diagnostics withheld')
  }
}

export async function adminLogin(page: Page, language: Language) {
  const context = nativeContext()
  await page.goto('/login')
  // Language is application preference only; never inject a session or a native grant.
  await page.evaluate((lang) => localStorage.setItem('starmin.lang', lang), language)
  await page.reload()
  await adminCredentialStep(page, async () => {
    await page.locator('#username').fill(context.localAdmin.username)
    await page.locator('#password').fill(privateFile(context.localAdmin.passwordFile))
    await page
      .getByRole('button', { name: adminText(language, 'auth.signIn'), exact: true })
      .click()
    await expect(page).toHaveURL(`${context.origins.admin}/mailboxes`)
  })
  const response = await page.request.get('/api/v1/auth/me')
  expect(response.status()).toBe(200)
  const me = await response.json()
  expect(me.role).toBe('admin')
  expect(me.can_manage && me.can_read_mail && me.can_view_audit).toBe(true)
}

/** Read-only application adapter readback against the real native fixture, not a mocked API. */
export async function adminRead<T>(page: Page, path: string): Promise<T> {
  if (!/^\/api\/v1\/(?:accounts|lists|audit|queue)(?:[/?]|$)/.test(path))
    throw new Error('Administrator readback requires an allowlisted read route')
  const response = await page.request.get(path)
  expect(response.status()).toBe(200)
  return response.json() as Promise<T>
}

/** Observe the real write; never intercept or synthesize a response. */
export async function adminMutation(
  page: Page,
  path: string,
  method: string,
  action: () => Promise<void>,
  status = 200,
) {
  const origin = nativeContext().origins.admin
  const pending = page.waitForResponse(
    (response) =>
      new URL(response.url()).origin === origin &&
      new URL(response.url()).pathname === path &&
      response.request().method() === method,
    { timeout: 15_000 },
  )
  const [response] = await Promise.all([pending, action()])
  expect(response.status()).toBe(status)
  return response
}

/** Read only the script blob returned by the owner's genuine native SieveScript/get. */
export async function adminSieveSource(user: NativeUser, blobId: string): Promise<string> {
  const context = nativeContext()
  if (!context.users.some((owner) => owner.accountId === user.accountId) || !blobId)
    throw new Error('Native Sieve readback requires an owned fixture account and blob')
  const path = `/jmap/download/${encodeURIComponent(user.accountId)}/${encodeURIComponent(blobId)}/script.sieve?type=application%2Fsieve`
  try {
    const response = await fetch(new URL(path, context.origins.native), {
      headers: {
        authorization: `Bearer ${validateNativeBearer(privateFile(user.nativeOwnBearerFile))}`,
      },
      redirect: 'error',
      signal: AbortSignal.timeout(15_000),
    })
    if (!response.ok || !response.body) throw new Error('Native script download rejected')
    let size = 0
    let source = ''
    const decoder = new TextDecoder()
    const reader = response.body.getReader()
    while (true) {
      const chunk = await reader.read()
      if (chunk.done) break
      size += chunk.value.byteLength
      if (size > 256 * 1024) throw new Error('Native script exceeds its readback bound')
      source += decoder.decode(chunk.value, { stream: true })
    }
    return source + decoder.decode()
  } catch {
    // Fetch causes can contain native URLs and bearer headers; never retain them.
    throw new Error('Verified owner-only native Sieve readback failed')
  }
}

export const test = base.extend({
  baseURL: async ({ browserName }, provide) => {
    if (browserName !== 'chromium') throw new Error('Native fixture CA trust requires Chromium')
    await provide(nativeContext().origins.admin)
  },
})
export { expect }
