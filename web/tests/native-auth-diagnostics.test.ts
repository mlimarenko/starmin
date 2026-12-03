import { describe, expect, it } from 'vitest'
import { NativeAuthDiagnostics } from './native-auth-diagnostics'

const origins = { user: 'https://webmail.example.com', native: 'https://mail.example.com' }

describe('native OAuth failure diagnostics', () => {
  it('distinguishes a rejected callback redirect from a completed application redirect', () => {
    const diagnostics = new NativeAuthDiagnostics(origins)
    diagnostics.observe(`${origins.user}/api/v1/auth/sso/callback?code=private`, 303, '/')
    expect(diagnostics.failureMessage()).toContain('"callbackDestination":"application"')
    diagnostics.observe(
      `${origins.user}/api/v1/auth/sso/callback?code=private`,
      303,
      '/sign-in?error=private',
    )
    diagnostics.location(`${origins.user}/sign-in?error=private`)
    expect(diagnostics.failureMessage()).toContain('"callbackDestination":"sign-in"')
    expect(diagnostics.failureMessage()).toContain('"pageDestination":"sign-in"')
    expect(diagnostics.failureMessage()).not.toContain('private')
  })

  it('classifies final locations without retaining paths, parameters, credentials or fragments', () => {
    for (const [url, destination] of [
      [`${origins.user}/mail`, 'application'],
      [`${origins.user}/mail?code=private#private`, 'application-query'],
      [`${origins.user}/api/v1/auth/sso/callback?state=private`, 'api'],
      [`${origins.native}/login?nonce=private`, 'native'],
      [`${origins.user}/private`, 'other'],
      ['https://private.example.org/private', 'other'],
      ['https://private:private@webmail.example.com/mail#private', 'application'],
      ['https://[private', 'other'],
    ]) {
      const diagnostics = new NativeAuthDiagnostics(origins)
      diagnostics.location(url)
      expect(diagnostics.failureMessage()).toContain(`"pageDestination":"${destination}"`)
      expect(diagnostics.failureMessage()).not.toMatch(/private|example\.|https:/)
    }
  })

  it('does not treat unrelated redirects as a callback outcome', () => {
    const diagnostics = new NativeAuthDiagnostics(origins)
    diagnostics.observe(`${origins.native}/login`, 303, '/private')
    diagnostics.observe(`${origins.user}/api/v1/auth/sso/callback`, 500, '/private')
    expect(diagnostics.failureMessage()).not.toContain('callbackDestination')
    expect(diagnostics.failureMessage()).not.toContain('private')
  })

  it('identifies the failed phase without including an underlying browser error', () => {
    const diagnostics = new NativeAuthDiagnostics(origins)
    diagnostics.stage('callback')
    expect(diagnostics.failureMessage()).toContain('"stage":"callback"')
    expect(diagnostics.failureMessage()).toContain('"responses":{}')
    expect(diagnostics.failureMessage()).toContain('credential and callback diagnostics withheld')
  })

  it('keeps the native login API rejection status even after a later successful response', () => {
    const diagnostics = new NativeAuthDiagnostics(origins)
    diagnostics.observe(`${origins.native}/api/auth`, 429)
    diagnostics.observe(`${origins.native}/api/auth`, 200)
    expect(diagnostics.failureMessage()).toContain(
      '"native-auth":{"status":200,"failures":1,"lastFailureStatus":429}',
    )
  })

  it('retains only fixed endpoint names, never URL credentials, query or fragment values', () => {
    const diagnostics = new NativeAuthDiagnostics(origins)
    for (const [origin, path, endpoint] of [
      [origins.user, '/sign-in', 'sign-in'],
      [origins.user, '/api/v1/auth/sso/start', 'sso-start'],
      [origins.user, '/api/v1/auth/sso/callback', 'sso-callback'],
      [origins.native, '/login', 'native-login'],
      [origins.native, '/api/auth', 'native-auth'],
    ]) {
      const url = new URL(path, origin)
      url.username = 'private-user'
      url.password = 'private-password'
      url.search = '?code=private-code&state=private-state&nonce=private-nonce'
      url.hash = 'private-fragment'
      diagnostics.observe(url.href, 302)
      expect(diagnostics.failureMessage()).toContain(`"${endpoint}":{"status":302,"failures":0}`)
    }
    expect(diagnostics.failureMessage()).not.toMatch(/private-|example\.com|https:|\/api|\/login/)
  })

  it('ignores unknown paths, foreign origins and malformed URLs', () => {
    const diagnostics = new NativeAuthDiagnostics(origins)
    for (const url of [
      'not-a-url-private',
      'https://foreign.example.org/api/auth',
      `${origins.native}/api`,
      `${origins.native}/api/auth/private-token`,
      `${origins.user}/api/auth`,
      `${origins.native}/api/v1/auth/sso/callback`,
      `${origins.user}/sign-in/private-token`,
    ])
      diagnostics.observe(url, 502)
    expect(diagnostics.failureMessage()).toContain('"responses":{}')
    expect(diagnostics.failureMessage()).not.toContain('private')
  })

  it('rejects non-HTTP status values and untrusted stage names', () => {
    const diagnostics = new NativeAuthDiagnostics(origins)
    for (const status of [NaN, Infinity, 99, 600, 401.5, 'private-status' as unknown as number])
      diagnostics.observe(`${origins.native}/api/auth`, status)
    diagnostics.stage('private-stage' as Parameters<NativeAuthDiagnostics['stage']>[0])
    expect(diagnostics.failureMessage()).toContain('"stage":"unknown"')
    expect(diagnostics.failureMessage()).toContain('"responses":{}')
    expect(diagnostics.failureMessage()).not.toContain('private')
  })

  it('bounds counters without retaining the response sequence', () => {
    const diagnostics = new NativeAuthDiagnostics(origins)
    for (let index = 0; index < 1001; index++)
      diagnostics.observe(`${origins.native}/api/auth`, 429)
    expect(diagnostics.failureMessage()).toContain(
      '"native-auth":{"status":429,"failures":1000,"lastFailureStatus":429}',
    )
    expect(diagnostics.failureMessage().length).toBeLessThan(300)
  })
})
