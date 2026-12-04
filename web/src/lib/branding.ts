import type { CSSProperties } from 'react'
import { createContext, useContext } from 'react'
import { useI18n } from '@/i18n/provider'
import { adminPath } from '@/lib/admin-path'

/**
 * The branding document as the two SPAs render it. The generated API types describe the wire
 * shape; this is the shared UI view so panel and webmail can import one definition without
 * depending on each other's generated modules.
 */
export interface BrandingColours {
  primary: string
  accent: string
}

export interface BrandingDocument {
  product_name: string
  logo_text: string
  light: BrandingColours
  dark: BrandingColours
  favicon_version?: string | null
}

export const BrandingContext = createContext<BrandingDocument | undefined>(undefined)

export function useBrandName(): string {
  const brand = useContext(BrandingContext)
  const { t } = useI18n()
  return brand?.product_name ?? t('common.appName')
}

/** Pick the higher-contrast foreground, including very light custom brand colours. */
export function colourForeground(hex: string): string {
  const components = [1, 3, 5].map((offset) => {
    const value = Number.parseInt(hex.slice(offset, offset + 2), 16) / 255
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4
  })
  const luminance = components[0] * 0.2126 + components[1] * 0.7152 + components[2] * 0.0722
  return (luminance + 0.05) / 0.05 >= 1.05 / (luminance + 0.05) ? '#000000' : '#ffffff'
}

export function themeStyle(theme: BrandingColours): CSSProperties {
  return {
    '--primary': theme.primary,
    '--primary-foreground': colourForeground(theme.primary),
    '--accent': theme.accent,
    '--accent-foreground': colourForeground(theme.accent),
    '--ring': theme.primary,
    '--sidebar-primary': theme.primary,
    '--sidebar-primary-foreground': colourForeground(theme.primary),
    '--sidebar-accent': theme.accent,
    '--sidebar-accent-foreground': colourForeground(theme.accent),
    '--sidebar-ring': theme.primary,
  } as CSSProperties
}

export function faviconUrl(brand?: BrandingDocument): string {
  return brand?.favicon_version
    ? adminPath(`/api/v1/branding/favicon?v=${encodeURIComponent(brand.favicon_version)}`)
    : adminPath('/favicon.svg')
}
