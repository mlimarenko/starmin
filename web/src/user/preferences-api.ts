/**
 * Typed preferences operations for the mail-user surface, all through the generated
 * personal SDK (`@/api/user-generated`). Error unwrapping reuses the panel's
 * `unwrap`, which turns a failed response into an `ApiError` carrying the stable
 * backend `code` the i18n catalogue translates. No DTO is copied by hand.
 *
 * The read hook and its shared cache key live here beside the transport so the
 * component-only `presentation.tsx` can export just its wrapper (the repository's
 * react-refresh lint forbids a component file that also exports a hook).
 */
import { useIsMutating, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import { unwrap } from '@/api/client'
import {
  userPreferencesGet as sdkGet,
  userPreferencesPut as sdkPut,
} from '@/api/user-generated/sdk.gen'
import type { Preferences } from '@/api/user-generated/types.gen'

export type { Preferences }

/** The one cache entry every presentation consumer shares. */
export const USER_PREFERENCES_KEY = ['mail-user', 'preferences'] as const

/** The one mutation key and scope id: whole-document preferences writers serialize on it. */
const PREFERENCES_MUTATION_KEY = ['mail-user', 'preferences', 'write'] as const
const PREFERENCES_SCOPE_ID = 'mail-user.preferences.write'

/** Built-in presentation used until the native document resolves, and if it cannot be read. */
const DEFAULT_PREFERENCES: Preferences = {
  locale: 'auto',
  theme: 'system',
  density: 'comfortable',
  messages_per_page: 25,
}

async function getPreferences(): Promise<Preferences> {
  return unwrap(await sdkGet())
}

/** The single query behind both the wrapper and `useUserPreferences`; TanStack dedupes the key. */
export function usePreferencesQuery() {
  return useQuery({
    queryKey: USER_PREFERENCES_KEY,
    queryFn: getPreferences,
    retry: false,
    // Lazy page subscribers must not restart a failed shell read merely by mounting.
    retryOnMount: false,
    staleTime: Infinity,
  })
}

/** The signed-in user's presentation preferences; defaults until the document is available. */
export function useUserPreferences(): Preferences {
  return usePreferencesQuery().data ?? DEFAULT_PREFERENCES
}

/**
 * The single whole-document preferences writer, shared by the shell language control and the
 * Settings page. The mutation key plus `scope.id` serialize writers on one QueryClient: a queued
 * writer's `mutationFn` runs only after the previous writer's `mutationFn` has fed the cache and
 * settled, so it reads the merged document and carries every confirmed field. Edits are a partial
 * overlay on the authoritative document; the writer fails closed when the read has not succeeded.
 * No optimistic write is made, because `onMutate` runs before scope admission and could be rolled
 * back out of order.
 */
export function usePreferencesMutation(onError?: (error: unknown) => void) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationKey: PREFERENCES_MUTATION_KEY,
    scope: { id: PREFERENCES_SCOPE_ID },
    mutationFn: async (edits: Partial<Preferences>) => {
      const queryCache = queryClient.getQueryCache()
      const current = queryClient.getQueryData<Preferences>(USER_PREFERENCES_KEY)
      if (!current) throw new Error('preferences are not loaded')
      // Capture the served entry so a late reply cannot resurrect a replaced or cleared cache.
      const served = queryCache.find({ queryKey: USER_PREFERENCES_KEY })
      const saved = await unwrap(await sdkPut({ body: { ...current, ...edits } }))
      if (
        queryCache.find({ queryKey: USER_PREFERENCES_KEY }) === served &&
        queryClient.getQueryData(USER_PREFERENCES_KEY) !== undefined
      ) {
        queryClient.setQueryData(USER_PREFERENCES_KEY, saved)
      }
      return saved
    },
    onError: (error) => {
      onError?.(error)
    },
  })
}

/** True while any whole-document preferences writer is in flight or queued in the shared scope. */
export function usePreferencesBusy(): boolean {
  return useIsMutating({ mutationKey: PREFERENCES_MUTATION_KEY }) > 0
}
