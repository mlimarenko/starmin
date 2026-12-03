import { describe, expect, it } from 'vitest'
import { serverSettingsPatch } from '@/lib/server'
import type { SettingsPatch, SettingsSection } from '@/api/endpoints'

describe('server one-object dirty patches', () => {
  const stored: SettingsPatch = {
    section: 'jmap',
    changes: { maxRequestSize: 1234, maxConcurrentUploads: 4, maxMethodCalls: 16 },
  }
  it('preserves omitted fields and distinguishes clearing from unchanged', () => {
    expect(serverSettingsPatch(stored, { maxRequestSize: '1234' })).toBeNull()
    expect(serverSettingsPatch(stored, { maxConcurrentUploads: '' })).toEqual({
      section: 'jmap',
      changes: { maxConcurrentUploads: null },
    })
    expect(serverSettingsPatch(stored, { maxMethodCalls: '8', unknown: '9' })).toEqual({
      section: 'jmap',
      changes: { maxMethodCalls: 8 },
    })
  })
  it('rejects unsafe integers, nonnullable clearing and batch-breaking limits', () => {
    for (const text of ['', '0', '-1', '1.5', '9007199254740992'])
      expect(() => serverSettingsPatch(stored, { maxRequestSize: text })).toThrow()
    expect(() => serverSettingsPatch(stored, { maxMethodCalls: '7' })).toThrow()
  })
  it('encodes native rates with bounded count and millisecond period', () => {
    const http: SettingsPatch = { section: 'http', changes: { rateLimitAnonymous: null } }
    expect(serverSettingsPatch(http, { rateLimitAnonymous: '2/5000' })).toEqual({
      section: 'http',
      changes: { rateLimitAnonymous: { count: 2, period: 5000 } },
    })
    for (const text of ['1', '0/1', '1/0', '1000001/1', '1/1/1'])
      expect(() => serverSettingsPatch(http, { rateLimitAnonymous: text })).toThrow()
  })
  it('changes only SMTP fallback values and requires per-field complex replacement consent', () => {
    const smtp: SettingsSection = {
      section: 'smtp-session',
      changes: {
        maxDuration: { value: 600000, conditional: true, complex: false },
        idleTimeout: { value: null, conditional: true, complex: true },
        transferLimit: { value: 10000, conditional: false, complex: false },
      },
    }
    expect(serverSettingsPatch(smtp, { maxDuration: '600000', idleTimeout: '' })).toBeNull()
    expect(serverSettingsPatch(smtp, { maxDuration: '1000' })).toEqual({
      section: 'smtp-session',
      changes: { maxDuration: { value: 1000 } },
    })
    expect(() => serverSettingsPatch(smtp, { idleTimeout: '3000' })).toThrow()
    expect(serverSettingsPatch(smtp, { idleTimeout: '3000' }, { idleTimeout: true })).toEqual({
      section: 'smtp-session',
      changes: { idleTimeout: { value: 3000, replaceComplex: true } },
    })
    expect(() =>
      serverSettingsPatch(smtp, { idleTimeout: '3000' }, { maxDuration: true }),
    ).toThrow()
    expect(() => serverSettingsPatch(smtp, { maxDuration: '' })).toThrow()
  })
})
