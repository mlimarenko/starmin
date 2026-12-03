import { useMutation, useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query'

import { config, logout, me } from '@/api/user-generated/sdk.gen'
import { ApiError, unwrap } from '@/api/client'
import { setUserCsrfToken } from './api'

export const userSessionKey = ['mail-user', 'session'] as const
let sessionGeneration = 0
const verifications = new WeakMap<QueryClient, Promise<void>>()

export const userAuthConfigQuery = {
  queryKey: ['mail-user', 'auth-config'] as const,
  queryFn: async () => unwrap(await config()),
  retry: false,
  staleTime: 30_000,
}

/**
 * The only failure that invalidates the in-memory CSRF and the cached identity is a definitive
 * local-session rejection: HTTP 401 (`auth.required`), which the backend returns when the session
 * cookie is missing, opaque-invalid, expired (absolute or idle), belongs to a foreign/secure-url
 * mismatch, or its owner/session-bound credential envelope cannot be decrypted.
 *
 * GET `me` returns the server-owned login snapshot and CSRF without native discovery, refresh or
 * grant resolution. It is not a current directory view or permission to access native data.
 * Non-401 failures (including origin-boundary 403, database errors and network failures) preserve
 * established CSRF so a transient failure does not prevent a later local logout.
 */
export function isDefinitiveAuthFailure(error: unknown): boolean {
  return error instanceof ApiError && error.status === 401
}

/** Credentials live only in HttpOnly cookies. CSRF stays in memory, never storage. */
export async function loadUserSession() {
  const generation = sessionGeneration
  try {
    const session = await unwrap(await me())
    if (generation === sessionGeneration) setUserCsrfToken(session.csrf_token)
    return session
  } catch (error) {
    if (generation === sessionGeneration && isDefinitiveAuthFailure(error)) {
      sessionGeneration += 1
      setUserCsrfToken(null)
    }
    throw error
  }
}

/** Shared by confirmed local-session rejection and successful local logout. */
export async function clearUserSession(queryClient: QueryClient): Promise<void> {
  sessionGeneration += 1
  setUserCsrfToken(null)
  await queryClient.cancelQueries({ queryKey: ['mail-user'] })
  queryClient.removeQueries({ queryKey: ['mail-user'] })
  if (window.location.pathname !== '/sign-in') window.location.assign('/sign-in')
}

/** A native-data 401 is not local-session proof. Force and deduplicate the existing local probe. */
export function verifyUserSession(queryClient: QueryClient): Promise<void> {
  const current = verifications.get(queryClient)
  if (current) return current
  const verification = queryClient
    .fetchQuery({
      queryKey: userSessionKey,
      queryFn: loadUserSession,
      staleTime: 0,
      retry: false,
    })
    .then(() => undefined)
    .catch(async (error: unknown) => {
      if (isDefinitiveAuthFailure(error)) await clearUserSession(queryClient)
    })
    .finally(() => verifications.delete(queryClient))
  verifications.set(queryClient, verification)
  return verification
}

/** Clear all user data after logout, not just the identity query. */
export function useUserSession() {
  const queryClient = useQueryClient()
  const session = useQuery({
    queryKey: userSessionKey,
    queryFn: loadUserSession,
    retry: false,
    staleTime: 0,
    refetchOnWindowFocus: true,
  })
  const signOut = useMutation({
    mutationFn: async () => unwrap(await logout()),
    onSuccess: () => clearUserSession(queryClient),
  })
  return { ...session, logout: signOut }
}
