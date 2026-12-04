/**
 * HTTP plumbing shared by the generated SDK and the hand-written calls for
 * sections that are not in `backend/openapi.yaml` yet.
 *
 * Rules of the API: requests are same-origin under `/api/v1`, the session lives
 * in an HttpOnly cookie, state-changing requests carry `X-CSRF-Token` from
 * `GET /auth/me`, and a lost session (401) sends the browser back to `/login`.
 */

import type { CreateClientConfig } from './generated/client.gen'
import { adminPath } from '@/lib/admin-path'

const CSRF_HEADER = 'X-CSRF-Token'
const SAFE_METHODS = new Set(['GET', 'HEAD', 'OPTIONS'])
const AUTH_PREFIX = '/api/v1/auth/'

let csrfToken: string | null = null

export function setCsrfToken(token: string | null): void {
  csrfToken = token
}

type UnauthorizedHandler = () => void

function defaultUnauthorizedHandler(): void {
  const login = adminPath('/login')
  if (typeof location === 'undefined' || location.pathname === login) return
  const returnTo = location.pathname + location.search + location.hash
  location.assign(`${login}?return_to=${encodeURIComponent(returnTo)}`)
}

let unauthorizedHandler: UnauthorizedHandler = defaultUnauthorizedHandler

/** Install a custom 401 handler (the default navigates to `/login`). */
export function setUnauthorizedHandler(handler: UnauthorizedHandler | null): void {
  unauthorizedHandler = handler ?? defaultUnauthorizedHandler
}

/** Auth endpoints answer 401 for a normal reason (probe, wrong password), not an expired session. */
export function isAuthRequest(url: string): boolean {
  let path = url
  try {
    path = new URL(url, 'http://localhost').pathname
  } catch {
    // keep the raw value; every panel path is a normal URL in practice
  }
  return path.startsWith(adminPath(AUTH_PREFIX))
}

/**
 * `fetch` for the panel: adds the CSRF header to state-changing requests and
 * turns a 401 outside the auth endpoints into the session-expired redirect.
 */
export const apiFetch: typeof fetch = async (input, init) => {
  const request = new Request(input, init)
  if (!SAFE_METHODS.has(request.method) && csrfToken) {
    request.headers.set(CSRF_HEADER, csrfToken)
  }
  const response = await fetch(request)
  if (response.status === 401 && !isAuthRequest(request.url)) {
    unauthorizedHandler()
  }
  return response
}

/** Error from the API, carrying the stable `code` the UI translates. */
export class ApiError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.code = code
  }
}

export function isApiError(error: unknown): error is ApiError {
  return error instanceof ApiError
}

interface ErrorBody {
  code: string
  message: string
}

function isErrorBody(value: unknown): value is ErrorBody {
  return (
    typeof value === 'object' &&
    value !== null &&
    typeof (value as ErrorBody).code === 'string' &&
    typeof (value as ErrorBody).message === 'string'
  )
}

async function readBody(response: Response): Promise<unknown> {
  try {
    return await response.clone().json()
  } catch {
    return null
  }
}

/** Build an `ApiError` from a failed response, using an already parsed body when available. */
export async function errorFromResponse(response: Response, body?: unknown): Promise<ApiError> {
  const parsed = body ?? (await readBody(response))
  if (isErrorBody(parsed)) {
    return new ApiError(response.status, parsed.code, parsed.message)
  }
  return new ApiError(response.status, `http.${response.status}`, response.statusText || 'error')
}

export interface SdkResult<T> {
  data?: T
  error?: unknown
  response?: Response
}

/** Unwrap an `@hey-api` SDK result: return the data or throw the API error. */
export async function unwrap<T>(result: SdkResult<T>): Promise<T> {
  const response = result.response
  if (!response) throw new ApiError(0, 'internal', 'no response')
  if (!response.ok) {
    throw await errorFromResponse(response, result.error)
  }
  return result.data as T
}

/**
 * Initial configuration of the generated client, referenced from
 * `openapi-ts.config.ts` as the `runtimeConfigPath`: same-origin cookies and the
 * panel `fetch` that carries the CSRF header and the 401 redirect.
 */
export const createClientConfig: CreateClientConfig = (config) => ({
  ...config,
  baseUrl: adminPath(''),
  credentials: 'same-origin',
  fetch: apiFetch,
})
