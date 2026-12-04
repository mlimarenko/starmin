import { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react'
import type { ReactNode } from 'react'

import {
  detectLanguage,
  findErrorMessage,
  formatError,
  LANGUAGE_STORAGE_KEY,
  translate,
} from './index'
import type { Language, MessageParams } from './index'

interface I18nValue {
  lang: Language
  /** Apply an explicit language choice and remember it for this device. */
  setLang: (lang: Language) => void
  /** Drop the remembered choice and follow the browser language again. */
  clearLang: () => void
  /** Translate a catalogue key; unknown keys return the key itself. */
  t: (key: string, params?: MessageParams) => string
  /** Message for an API error code, or `undefined` when it is not translated. */
  translateCode: (code: string) => string | undefined
  /** Human text for an error, translated by its `code`. */
  formatError: (error: unknown) => string
}

const I18nContext = createContext<I18nValue | null>(null)

function detectedLanguage(): Language {
  return detectLanguage(typeof navigator === 'undefined' ? undefined : navigator.language)
}

function storedLanguage(storageKey: string): Language {
  if (typeof localStorage !== 'undefined') {
    const stored = localStorage.getItem(storageKey)
    if (stored === 'en' || stored === 'ru') return stored
  }
  return detectedLanguage()
}

export function I18nProvider({
  children,
  storageKey = LANGUAGE_STORAGE_KEY,
}: {
  children: ReactNode
  storageKey?: string
}) {
  const [lang, setLangState] = useState<Language>(() => storedLanguage(storageKey))

  useEffect(() => {
    document.documentElement.lang = lang
  }, [lang])

  // Only an explicit choice is remembered; `clearLang` restores browser detection, so a
  // device cannot keep a stale language after the account switches back to `auto`.
  const setLang = useCallback(
    (next: Language) => {
      if (typeof localStorage !== 'undefined') localStorage.setItem(storageKey, next)
      setLangState(next)
    },
    [storageKey],
  )

  const clearLang = useCallback(() => {
    if (typeof localStorage !== 'undefined') localStorage.removeItem(storageKey)
    setLangState(detectedLanguage())
  }, [storageKey])

  const value = useMemo<I18nValue>(
    () => ({
      lang,
      setLang,
      clearLang,
      t: (key, params) => translate(lang, key, params),
      translateCode: (code) => findErrorMessage(lang, code),
      formatError: (error) => formatError(error, lang),
    }),
    [lang, setLang, clearLang],
  )

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>
}

export function useI18n(): I18nValue {
  const value = useContext(I18nContext)
  if (!value) throw new Error('useI18n must be used inside <I18nProvider>')
  return value
}
