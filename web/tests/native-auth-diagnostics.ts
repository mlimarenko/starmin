const stages = [
  'sign-in',
  'start',
  'native-login',
  'authorization',
  'credentials',
  'callback',
  'binding',
] as const

type Stage = (typeof stages)[number]
type Endpoint = 'sign-in' | 'sso-start' | 'sso-callback' | 'native-login' | 'native-auth'
type Observation = { status: number; failures: number; lastFailureStatus?: number }
type Destination = 'application' | 'application-query' | 'sign-in' | 'api' | 'native' | 'other'

/** Retain only fixed stages/endpoints and numeric statuses, never OAuth URLs or error objects. */
export class NativeAuthDiagnostics {
  #origins: { user: string; native: string }
  #stage: Stage | 'unknown' = 'sign-in'
  #responses = new Map<Endpoint, Observation>()
  #callbackDestination?: Destination
  #pageDestination?: Destination

  constructor(origins: { user: string; native: string }) {
    this.#origins = origins
  }

  stage(value: Stage) {
    this.#stage = stages.includes(value) ? value : 'unknown'
  }

  observe(rawUrl: string, status: number, redirect?: string) {
    if (!Number.isInteger(status) || status < 100 || status > 599) return
    let url: URL
    try {
      url = new URL(rawUrl)
    } catch {
      return
    }
    let endpoint: Endpoint | undefined
    if (url.origin === this.#origins.user) {
      if (url.pathname === '/sign-in') endpoint = 'sign-in'
      else if (url.pathname === '/api/v1/auth/sso/start') endpoint = 'sso-start'
      else if (url.pathname === '/api/v1/auth/sso/callback') endpoint = 'sso-callback'
    } else if (url.origin === this.#origins.native) {
      if (url.pathname === '/login') endpoint = 'native-login'
      else if (url.pathname === '/api/auth') endpoint = 'native-auth'
    }
    if (!endpoint) return
    if (endpoint === 'sso-callback' && status >= 300 && status < 400 && redirect)
      this.#callbackDestination = this.#destination(redirect)
    const previous = this.#responses.get(endpoint)
    this.#responses.set(endpoint, {
      status,
      failures: Math.min(1000, (previous?.failures ?? 0) + Number(status >= 400)),
      ...(status >= 400
        ? { lastFailureStatus: status }
        : previous?.lastFailureStatus === undefined
          ? {}
          : { lastFailureStatus: previous.lastFailureStatus }),
    })
  }

  location(rawUrl: string) {
    this.#pageDestination = this.#destination(rawUrl)
  }

  #destination(rawUrl: string): Destination {
    try {
      const url = new URL(rawUrl, this.#origins.user)
      if (url.origin === this.#origins.native) return 'native'
      if (url.origin !== this.#origins.user) return 'other'
      if (url.pathname === '/sign-in') return 'sign-in'
      if (url.pathname.startsWith('/api/')) return 'api'
      if (['/', '/mail', '/contacts', '/calendar', '/rules', '/preferences'].includes(url.pathname))
        return url.search ? 'application-query' : 'application'
    } catch {
      // Malformed URLs have no diagnostic content worth retaining.
    }
    return 'other'
  }

  failureMessage() {
    return `Native OAuth browser flow failed: ${JSON.stringify({
      schema: 'native-oauth-diagnostics/v1',
      stage: this.#stage,
      responses: Object.fromEntries(this.#responses),
      callbackDestination: this.#callbackDestination,
      pageDestination: this.#pageDestination,
    })} (credential and callback diagnostics withheld)`
  }
}
