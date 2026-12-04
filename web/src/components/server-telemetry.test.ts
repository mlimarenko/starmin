import { describe, expect, it } from 'vitest'

import { validEventName } from '@/lib/server'

describe('event-level name validation', () => {
  it('accepts the native two-part lowercase form', () => {
    for (const event of ['auth.failed', 'acme.auth-start', 'a.b', 'auth.failed-2']) {
      expect(validEventName(event)).toBe(true)
    }
  })

  it('rejects names outside the native grammar and length', () => {
    for (const event of [
      '',
      'Auth.failed',
      'auth..failed',
      'auth.failed.',
      '.auth.failed',
      '1auth.failed',
      'auth.-failed',
      'auth.failed--x',
      'auth.failed-',
      'auth.failed.extra',
      'auth-failed.auth-failed.auth-failed.auth-failed.auth-failed',
    ]) {
      expect(validEventName(event)).toBe(false)
    }
  })
})
