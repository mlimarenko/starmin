import { useContext, useEffect } from 'react'
import type { ReactNode } from 'react'
import { useQuery } from '@tanstack/react-query'

import { brandingQuery } from '@/api/queries'
import { useI18n } from '@/i18n/provider'
import { BrandingContext, faviconUrl, themeStyle } from '@/lib/branding'
import type { BrandingColours, BrandingDocument } from '@/lib/branding'

function cssTokens(theme: BrandingColours): string {
  return Object.entries(themeStyle(theme))
    .map(([key, value]) => `${key}:${value}`)
    .join(';')
}

/**
 * Apply one branding document to the current page: title, favicon and the colour tokens both
 * themes read. The shell and the sign-in page render `BrandingChrome`; the panel fetches its
 * document through `BrandingProvider`, while the personal surface supplies the same document
 * from its own listener.
 */
export function BrandingChrome({
  document: brand,
  children,
}: {
  document?: BrandingDocument
  children: ReactNode
}) {
  useEffect(() => {
    if (!brand) return
    document.title = brand.product_name
    let icon = document.querySelector<HTMLLinkElement>('link[rel="icon"]')
    if (!icon) {
      icon = document.createElement('link')
      icon.rel = 'icon'
      document.head.append(icon)
    }
    icon.href = faviconUrl(brand)
    icon.type = brand.favicon_version ? 'image/png' : 'image/svg+xml'
  }, [brand])
  return (
    <BrandingContext value={brand}>
      {brand ? (
        <style>{`:root{${cssTokens(brand.light)}}.dark{${cssTokens(brand.dark)}}`}</style>
      ) : null}
      {children}
    </BrandingContext>
  )
}

export function BrandingProvider({ children }: { children: ReactNode }) {
  const { data } = useQuery(brandingQuery)
  return <BrandingChrome document={data}>{children}</BrandingChrome>
}

export function BrandLogo() {
  const brand = useContext(BrandingContext)
  const { t } = useI18n()
  const text = brand?.logo_text ?? t('common.appName')
  return (
    <span className="flex min-w-0 items-center gap-2">
      <img src={faviconUrl(brand)} className="size-7 shrink-0 rounded-md" alt="" />
      <span className="truncate" title={text}>
        {text}
      </span>
    </span>
  )
}
