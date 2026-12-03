/**
 * The public branding document on the personal listener.
 *
 * The webmail shell and its sign-in page carry the operator's brand exactly like the panel
 * does; the document is the same public read, served by the personal API tree. The generated
 * personal SDK owns the wire shape, `unwrap` maps failures to the translated `ApiError`.
 */
import { queryOptions } from '@tanstack/react-query'

import { unwrap } from '@/api/client'
import { userBrandingGet } from '@/api/user-generated/sdk.gen'

export const userBrandingQuery = queryOptions({
  queryKey: ['branding', 'document'] as const,
  queryFn: async () => unwrap(await userBrandingGet()),
  retry: false,
  staleTime: 60_000,
})
