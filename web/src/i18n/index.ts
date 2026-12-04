/**
 * Translation lookup. The catalogues are plain nested JSON; `t("mailboxes.title")`
 * walks the path. Missing keys fall back to English, then to the key itself.
 *
 * Backend messages and transport exceptions are not user-facing text. Unknown
 * error codes use a localized generic error — see `formatError`.
 */
import en from './en.json' with { type: 'json' }
import ru from './ru.json' with { type: 'json' }

export const catalogs = { en, ru } as const

export type Language = keyof typeof catalogs

export const LANGUAGE_STORAGE_KEY = 'starmin.lang'
export const USER_LANGUAGE_STORAGE_KEY = 'starmin.user.lang'

export type MessageParams = Record<string, string | number>

function lookup(messages: unknown, key: string): string | undefined {
  let node: unknown = messages
  for (const part of key.split('.')) {
    if (typeof node !== 'object' || node === null) return undefined
    node = (node as Record<string, unknown>)[part]
  }
  return typeof node === 'string' ? node : undefined
}

export function detectLanguage(tag?: string | null): Language {
  return (tag ?? '').toLowerCase().startsWith('ru') ? 'ru' : 'en'
}

export function interpolate(text: string, params?: MessageParams): string {
  if (!params) return text
  return text.replace(/\{\{(\w+)\}\}/g, (match, name: string) =>
    Object.hasOwn(params, name) ? String(params[name]) : match,
  )
}

/** Message for a key in a language, or `undefined` when the catalogue has no entry. */
export function findMessage(lang: Language, key: string): string | undefined {
  return lookup(catalogs[lang], key) ?? lookup(catalogs.en, key)
}

interface ErrorCatalogue {
  errors?: Record<string, string>
}

/**
 * Message for an API error code. Error codes contain dots (`address.taken`),
 * so they are looked up as literal keys inside `errors`, never as a dotted path.
 */
export function findErrorMessage(lang: Language, code: string): string | undefined {
  const local = (catalogs[lang] as ErrorCatalogue).errors
  const fallback = (catalogs.en as ErrorCatalogue).errors
  return local?.[code] ?? fallback?.[code]
}

export function translate(lang: Language, key: string, params?: MessageParams): string {
  const message = findMessage(lang, key)
  return message === undefined ? key : interpolate(message, params)
}

/** Every leaf key of a catalogue, dotted. Used to keep en and ru in sync. */
export function flattenKeys(messages: unknown, prefix = ''): string[] {
  if (typeof messages !== 'object' || messages === null) return []
  const keys: string[] = []
  for (const [name, value] of Object.entries(messages as Record<string, unknown>)) {
    const key = prefix ? `${prefix}.${name}` : name
    if (typeof value === 'string') {
      keys.push(key)
    } else if (typeof value === 'object' && value !== null) {
      keys.push(...flattenKeys(value, key))
    }
  }
  return keys.sort()
}

interface ErrorLike {
  code?: unknown
}

function asErrorLike(error: unknown): ErrorLike | undefined {
  return typeof error === 'object' && error !== null ? (error as ErrorLike) : undefined
}

function errorCode(error: unknown): string | undefined {
  const code = asErrorLike(error)?.code
  return typeof code === 'string' && code.length > 0 ? code : undefined
}

/** Translate a known code; never render an untrusted server or transport message. */
export function formatError(error: unknown, lang: Language): string {
  const code = errorCode(error)
  if (code) {
    const translated = findErrorMessage(lang, code)
    if (translated !== undefined) return translated
  }
  return findMessage(lang, 'common.error')!
}
