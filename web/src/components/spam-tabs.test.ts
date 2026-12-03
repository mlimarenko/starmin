import { describe, expect, it } from 'vitest'

import { DEFAULT_SPAM_TAB, SPAM_TABS, parseSpamTab } from './spam-tabs'

describe('parseSpamTab', () => {
  it('keeps every known tab', () => {
    for (const tab of SPAM_TABS) {
      expect(parseSpamTab(tab)).toBe(tab)
    }
  })

  it('falls back to the first tab for a missing or wrong value', () => {
    for (const value of [undefined, null, '', 'Rules', 'rule', 7, true, {}, [], 'nope']) {
      expect(parseSpamTab(value)).toBe(DEFAULT_SPAM_TAB)
    }
  })

  it('lists the workspace tabs in a stable order', () => {
    expect(SPAM_TABS).toEqual([
      'settings',
      'rules',
      'tags',
      'dnsbl',
      'attachments',
      'learning',
      'services',
    ])
  })
})
