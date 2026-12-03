import type { ReactNode } from 'react'
import { useQuery } from '@tanstack/react-query'

import { BrandingChrome } from '@/components/branding-provider'
import { userBrandingQuery } from './branding-api'

/** Personal-surface branding: the same public document the panel writes, read from this listener. */
export function UserBrandingProvider({ children }: { children: ReactNode }) {
  const { data } = useQuery(userBrandingQuery)
  return <BrandingChrome document={data}>{children}</BrandingChrome>
}
