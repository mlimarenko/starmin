/**
 * Central presentation preferences for the authenticated mail-user surface.
 *
 * The generated `Preferences` document is fetched once through `preferences-api` and kept in one
 * TanStack Query entry (`['mail-user','preferences']`); the wrapper and every page read that same
 * cache, so there is a single request and no hand-built DTO anywhere.
 *
 * Presentation never gates its children: logout must remain reachable while preferences are
 * pending or unavailable. Unmounting subscribers during a failed read would also restart the
 * query on every remount. Stored locale, colour mode and density apply when the document resolves.
 *
 * A stored value is applied once per distinct stored value: header menus change the rendered
 * language or theme immediately and persist them, and a still-unchanged document must not snap
 * the surface back in the moment before the save lands. `auto` language and `system` colour mode
 * keep whatever the browser reports.
 *
 * Integration contract (coordinator wires this):
 *   * wrap the authenticated shell body: `<UserPresentation>{children}</UserPresentation>`
 *   * read preferences in a page with `useUserPreferences()` from `./preferences-api`
 *     (returns the generated `Preferences`)
 *   * after a save, `queryClient.setQueryData(USER_PREFERENCES_KEY, saved)` reapplies everything.
 */
import { useEffect, useRef, type ReactNode } from 'react'
import { useTheme } from 'next-themes'

import { useI18n } from '@/i18n/provider'

import { usePreferencesQuery } from './preferences-api'
import type { Preferences } from './preferences-api'

/** Root attribute and classes the shared stylesheet keys density off. */
const DENSITY_ATTRIBUTE = 'data-density'

function applyDensity(density: Preferences['density']): void {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  root.setAttribute(DENSITY_ATTRIBUTE, density)
  root.classList.toggle('density-compact', density === 'compact')
  root.classList.toggle('density-comfortable', density === 'comfortable')
}

export function UserPresentation({ children }: { children: ReactNode }) {
  const { lang, setLang, clearLang } = useI18n()
  const { theme, setTheme } = useTheme()
  const query = usePreferencesQuery()
  const preferences = query.data
  const appliedLocale = useRef<Preferences['locale'] | null>(null)
  const appliedTheme = useRef<Preferences['theme'] | null>(null)

  useEffect(() => {
    if (!preferences || appliedLocale.current === preferences.locale) return
    appliedLocale.current = preferences.locale
    // `auto` follows the browser: any device-local explicit choice is dropped. An explicit
    // stored choice replaces the browser-detected language once per distinct value.
    if (preferences.locale === 'auto') clearLang()
    else if (preferences.locale !== lang) setLang(preferences.locale)
  }, [preferences, lang, setLang, clearLang])

  useEffect(() => {
    if (!preferences || appliedTheme.current === preferences.theme) return
    appliedTheme.current = preferences.theme
    if (preferences.theme !== theme) setTheme(preferences.theme)
  }, [preferences, theme, setTheme])

  useEffect(() => {
    if (preferences) applyDensity(preferences.density)
  }, [preferences])

  return <>{children}</>
}
