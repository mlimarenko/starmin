import type { SettingsPatch, SettingsSection } from '@/api/endpoints'
import type { NumericFallback, NumericChange } from '@/api/generated/types.gen'

export interface ServerField {
  name: string
  rate?: boolean
  nullable?: boolean
  minimum?: number
  duration?: boolean
  fallback?: boolean
}

const retentionFields = [
  'expungeTrashAfter',
  'expungeSubmissionsAfter',
  'expungeShareNotifyAfter',
  'expungeSchedulingInboxAfter',
  'archiveDeletedEmailsFor',
  'archiveDeletedAccountsFor',
  'holdMtaReportsFor',
  'holdTracesFor',
  'holdMetricsFor',
]

/** One catalogue owns both rendered controls and dirty-patch validation. */
export const SERVER_FIELDS: Record<string, readonly ServerField[]> = {
  jmap: [
    { name: 'maxRequestSize' },
    { name: 'maxConcurrentRequests', nullable: true },
    { name: 'maxUploadSize' },
    { name: 'maxConcurrentUploads', nullable: true },
    { name: 'maxMethodCalls', minimum: 8 },
  ],
  imap: [
    { name: 'maxConcurrentConnections', nullable: true },
    { name: 'rateLimit', nullable: true, rate: true },
    { name: 'maxRequestSize' },
    { name: 'anonymousTimeout', duration: true },
    { name: 'authenticatedTimeout', duration: true },
    { name: 'idleTimeout', duration: true },
  ],
  http: [
    { name: 'rateLimitAuthenticated', rate: true, nullable: true },
    { name: 'rateLimitAnonymous', rate: true, nullable: true },
  ],
  retention: [
    ...retentionFields.map((name) => ({ name, nullable: true, duration: true })),
    { name: 'maxChangesHistory', nullable: true },
  ],
  'smtp-session': [
    { name: 'maxDuration', duration: true, fallback: true },
    { name: 'idleTimeout', duration: true, fallback: true },
    { name: 'transferLimit', fallback: true },
  ],
  'smtp-data': [
    { name: 'maxMessages', fallback: true },
    { name: 'maxReceivedHeaders', fallback: true },
    { name: 'maxMessageSize', fallback: true },
  ],
  'smtp-rcpt': [
    { name: 'maxFailures', fallback: true },
    { name: 'waitOnFail', duration: true, fallback: true },
    { name: 'maxRecipients', fallback: true },
  ],
  system: [{ name: 'maxConnections' }],
}

function integer(text: string, minimum = 1, maximum = Number.MAX_SAFE_INTEGER): number {
  if (!/^\d+$/.test(text)) throw new Error('invalid integer')
  const value = Number(text)
  if (!Number.isSafeInteger(value) || value < minimum || value > maximum)
    throw new Error('invalid integer')
  return value
}

export function serverFieldValue(value: unknown): string {
  if (value === null || value === undefined) return ''
  if (typeof value === 'number') return String(value)
  if (typeof value === 'object' && 'count' in value && 'period' in value)
    return `${value.count}/${value.period}`
  if (typeof value === 'object' && 'value' in value) return serverFieldValue(value.value)
  return ''
}

export function parseServerField(field: ServerField, text: string) {
  if ((text === '' || (field.rate && text === '/')) && field.nullable) return null
  if (field.rate) {
    const parts = text.split('/')
    if (parts.length !== 2) throw new Error('invalid rate')
    return { count: integer(parts[0], 1, 1_000_000), period: integer(parts[1]) }
  }
  return integer(text, field.minimum ?? 1)
}

/** Only dirty, supported fields enter one native singleton patch. */
export function serverSettingsPatch(
  stored: SettingsSection,
  draft: Record<string, string>,
  replacements: Record<string, boolean> = {},
): SettingsPatch | null {
  const changes: Record<string, number | null | { count: number; period: number } | NumericChange> =
    {}
  for (const field of SERVER_FIELDS[stored.section] ?? []) {
    if (!(field.name in stored.changes)) continue
    const text = draft[field.name]
    if (text === undefined) continue
    const original = (stored.changes as Record<string, unknown>)[field.name]
    if (field.fallback) {
      const fallback = original as NumericFallback
      if (text === '' && fallback.complex) continue
      const value = integer(text)
      if (fallback.value === value) continue
      if (fallback.complex && !replacements[field.name])
        throw new Error('complex default confirmation required')
      changes[field.name] = { value, ...(fallback.complex ? { replaceComplex: true } : {}) }
    } else {
      const value = parseServerField(field, text)
      if (JSON.stringify(value) !== JSON.stringify(original)) changes[field.name] = value
    }
  }
  return Object.keys(changes).length
    ? ({ section: stored.section, changes } as SettingsPatch)
    : null
}

/** Mirrors the native two-part event-name grammar, including the 50-character cap. */
export function validEventName(event: string) {
  if (event.length > 50) return false
  const parts = event.split('.')
  if (parts.length !== 2) return false
  return parts.every(
    (part) =>
      part.length > 0 &&
      part.length <= 64 &&
      /^[a-z][a-z0-9-]*$/.test(part) &&
      !part.endsWith('-') &&
      !part.includes('--'),
  )
}
