import { Outlet } from '@tanstack/react-router'
import { useEffect, useRef } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useTheme } from 'next-themes'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import { Toaster } from '@/components/ui/sonner'
import { BrandLogo } from '@/components/branding-provider'
import { LanguageMenu, ThemeMenu } from '@/components/preference-menus'
import type { Language } from '@/i18n'
import { useI18n } from '@/i18n/provider'
import { usePreferencesBusy, usePreferencesQuery, usePreferencesMutation } from './preferences-api'
import type { Preferences } from './preferences-api'
import { useUserSession, clearUserSession, isDefinitiveAuthFailure } from './session'
import { LoginPage } from './login'
import { UserPresentation } from './presentation'

/** The mail-user navigation; `/` is the signed-in landing page and counts as mail. */
const NAV: { href: string; labelKey: string }[] = [
  { href: '/mail', labelKey: 'webmail.mail' },
  { href: '/contacts', labelKey: 'webmail.contacts' },
  { href: '/calendar', labelKey: 'webmail.calendar' },
  { href: '/rules', labelKey: 'webmail.rules' },
  { href: '/preferences', labelKey: 'webmail.preferences' },
]

function isActive(href: string, pathname: string): boolean {
  if (href === '/mail') return pathname === '/mail' || pathname === '/'
  return pathname === href
}

/**
 * Language and colour-mode menus of the mail-user surface. They are children of the
 * authenticated chrome, so the canonical preferences mutation (and its query) only mounts
 * inside a real session, never on the sign-in surface. A choice applies immediately and is
 * persisted through the shared preferences writer; `auto` restores browser detection.
 */
function PreferenceMenus() {
  const { t, setLang, clearLang, formatError } = useI18n()
  const { setTheme } = useTheme()
  const preferences = usePreferencesQuery()
  const busy = usePreferencesBusy()
  const save = usePreferencesMutation((error) => toast.error(formatError(error)))
  const disabled = !preferences.data || busy
  const storedTheme = preferences.data?.theme ?? 'system'
  const storedLocale = preferences.data?.locale ?? 'auto'

  function chooseLocale(code: string) {
    const previous = storedLocale
    if (code === 'auto') clearLang()
    else setLang(code as Language)
    save.mutate(
      { locale: code as Preferences['locale'] },
      {
        // A failed save must not leave the device on a choice the account does not store.
        onError: () => {
          if (previous === 'auto') clearLang()
          else setLang(previous)
        },
      },
    )
  }

  function chooseTheme(value: string) {
    const previous = storedTheme
    // The device applies the mode at once; the stored document makes it the account default.
    setTheme(value)
    save.mutate({ theme: value as Preferences['theme'] }, { onError: () => setTheme(previous) })
  }

  return (
    <>
      <ThemeMenu value={storedTheme} onSelect={chooseTheme} disabled={disabled} />
      <LanguageMenu
        value={storedLocale}
        disabled={disabled}
        choices={[
          { code: 'auto', label: t('preferences.language.auto') },
          { code: 'en', label: 'English' },
          { code: 'ru', label: 'Русский' },
        ]}
        onSelect={chooseLocale}
      />
    </>
  )
}

export function Shell() {
  const { t } = useI18n()
  const queryClient = useQueryClient()
  const session = useUserSession()

  // Only a definitive local 401 ends the session; the canonical helper clears the CSRF, the
  // personal cache and redirects. A recoverable upstream failure keeps the trusted chrome and
  // sign-out reachable.
  const definitive = session.isError && isDefinitiveAuthFailure(session.error)
  const ended = useRef(false)
  useEffect(() => {
    if (location.pathname === '/sign-in' || !definitive || ended.current) return
    ended.current = true
    // Consume the helper's own outcome: it performs the sign-in redirect and must not reject.
    void clearUserSession(queryClient).catch(() => {})
  }, [definitive, queryClient])
  if (location.pathname === '/sign-in') return <Outlet />
  if (session.isPending)
    return (
      <p className="p-4" role="status">
        {t('common.loading')}
      </p>
    )
  // No session and no failure: the local sign-in form is the whole surface.
  if (!session.isError && !session.data) return <LoginPage />

  return (
    <UserPresentation>
      <div className="flex h-dvh flex-col bg-background text-foreground">
        <a
          href="#main"
          className="sr-only focus:not-sr-only focus:absolute focus:top-2 focus:left-2 focus:z-50 focus:rounded-md focus:bg-background focus:px-3 focus:py-2 focus:text-sm focus:shadow"
        >
          {t('common.skipToContent')}
        </a>
        <header className="z-10 flex min-h-12 shrink-0 flex-wrap items-center gap-x-2 gap-y-1 border-b bg-background/95 px-2 py-1 backdrop-blur md:flex-nowrap md:px-3">
          <BrandLogo />
          <nav
            aria-label={t('webmail.navigation')}
            className="order-last flex w-full min-w-0 flex-wrap items-center gap-1 text-sm md:order-none md:w-auto md:flex-1 lg:flex-nowrap"
          >
            {NAV.map((item) => {
              const active = isActive(item.href, location.pathname)
              return (
                <Button
                  key={item.href}
                  asChild
                  variant="ghost"
                  size="sm"
                  className={`min-h-11 px-2 md:min-h-0 md:px-3 ${active ? 'font-medium' : 'text-muted-foreground'}`}
                >
                  <a href={item.href} aria-current={active ? 'page' : undefined}>
                    {t(item.labelKey)}
                  </a>
                </Button>
              )
            })}
          </nav>
          <div className="ml-auto flex items-center gap-1">
            <PreferenceMenus />
            <Button
              variant="ghost"
              size="sm"
              disabled={session.logout.isPending}
              onClick={() => session.logout.mutate()}
            >
              {t('common.signOut')}
            </Button>
          </div>
        </header>
        {session.logout.isError ? (
          <p role="alert" className="px-4 py-2 text-destructive">
            {t('common.error')}
          </p>
        ) : null}
        <main id="main" className="min-h-0 min-w-0 flex-1 overflow-y-auto p-3 md:p-4">
          {session.isError ? (
            // Recoverable: keep the local sign-out action above; do not reveal cached mailbox data.
            <p role="alert" className="p-4 text-destructive">
              {t('common.error')}
            </p>
          ) : (
            <Outlet />
          )}
        </main>
        <Toaster position="top-center" richColors />
      </div>
    </UserPresentation>
  )
}
