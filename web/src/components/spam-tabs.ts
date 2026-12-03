/**
 * The anti-spam workspace is split into URL-backed tabs. The active tab lives in the
 * query string so a reload, a shared link and the browser history all restore the same
 * view; a missing or unknown value falls back to the first tab.
 */
export const SPAM_TABS = [
  'settings',
  'rules',
  'tags',
  'dnsbl',
  'attachments',
  'learning',
  'services',
] as const

export type SpamTab = (typeof SPAM_TABS)[number]

export const DEFAULT_SPAM_TAB: SpamTab = 'settings'

const KNOWN_TABS: ReadonlySet<string> = new Set(SPAM_TABS)

/** A known tab, or the default when the URL carries a missing or wrong value. */
export function parseSpamTab(value: unknown): SpamTab {
  return typeof value === 'string' && KNOWN_TABS.has(value) ? (value as SpamTab) : DEFAULT_SPAM_TAB
}
