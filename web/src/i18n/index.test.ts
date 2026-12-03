import { describe, expect, it } from 'vitest'

import { ApiError } from '@/api/client'

import {
  catalogs,
  detectLanguage,
  findMessage,
  findErrorMessage,
  flattenKeys,
  formatError,
  interpolate,
  translate,
} from './index'

describe('catalogues', () => {
  it('translates every literal personal UI message in both languages', () => {
    const sources = import.meta.glob<string>(['../user/**/*.tsx', '!../user/**/*.test.tsx'], {
      query: '?raw',
      import: 'default',
      eager: true,
    })
    for (const [path, source] of Object.entries(sources)) {
      for (const [, key] of source.matchAll(/\bt\(['"]([^'"]+)['"]/g)) {
        for (const lang of ['en', 'ru'] as const)
          expect.soft(findMessage(lang, key), `${path}: ${lang}:${key}`).toBeTruthy()
      }
    }
  })
  it('uses the error formatter for literal error codes in UI components and routes', () => {
    const sources = import.meta.glob<string>(
      ['../components/**/*.{ts,tsx}', '../routes/**/*.{ts,tsx}', '!../**/*.test.{ts,tsx}'],
      { query: '?raw', import: 'default', eager: true },
    )
    for (const [path, source] of Object.entries(sources)) {
      // Error codes are literal keys: t(), translate(), findMessage() and template paths
      // must all use formatError() rather than constructing a dotted errors path.
      expect(source, path).not.toMatch(/['"`]errors\./)
    }
  })
  it('keeps the English and Russian key sets identical', () => {
    expect(flattenKeys(catalogs.ru)).toEqual(flattenKeys(catalogs.en))
  })

  it('has no empty messages', () => {
    for (const [lang, messages] of Object.entries(catalogs)) {
      const flat = flattenKeys(messages)
      for (const key of flat) {
        const text = key.startsWith('errors.')
          ? findErrorMessage(lang as 'en' | 'ru', key.slice('errors.'.length))
          : findMessage(lang as 'en' | 'ru', key)
        expect(text?.trim(), `${lang}:${key}`).toBeTruthy()
      }
    }
  })
})

describe('formatError', () => {
  it('explains a UID-less export in both languages without claiming a native outage', () => {
    for (const language of ['en', 'ru'] as const) {
      const message = findErrorMessage(language, 'contact.export_uid_missing')
      expect(message).toBeTruthy()
      expect(
        formatError(
          new ApiError(409, 'contact.export_uid_missing', 'private upstream detail'),
          language,
        ),
      ).toBe(message)
      expect(message).not.toBe(findErrorMessage(language, 'stalwart.unavailable'))
      expect(message).not.toContain('private upstream detail')
    }
  })

  it('translates a known error code instead of showing the API message', () => {
    expect(formatError({ code: 'address.taken', message: 'address already in use' }, 'ru')).toBe(
      'Этот адрес уже занят.',
    )
  })

  it('never exposes API, transport or thrown-string details for unknown error shapes', () => {
    for (const language of ['en', 'ru'] as const) {
      for (const error of [
        new ApiError(418, 'teapot.unknown', 'private upstream detail'),
        new Error('private upstream detail'),
        { code: '', message: 'private upstream detail' },
        { message: 'private upstream detail' },
        'private upstream detail',
      ]) {
        expect(formatError(error, language)).toBe(findMessage(language, 'common.error'))
      }
    }
  })

  it('falls back to the generic error text when nothing is known', () => {
    expect(formatError(null, 'en')).toBe(findMessage('en', 'common.error'))
  })
})

describe('translate', () => {
  it('renders the selected block identity and update time in both languages', () => {
    for (const language of ['en', 'ru'] as const) {
      for (const [key, params] of [
        ['server.blocks.unblockAddress', { address: '192.0.2.21' }],
        ['server.blocks.success', { address: '192.0.2.21' }],
        ['server.blocks.otherReason', { reason: 'fixtureReason' }],
        ['server.blocks.asOf', { at: '2026-01-01 10:00' }],
      ] as const) {
        const message = translate(language, key, params)
        for (const value of Object.values(params)) expect(message).toContain(String(value))
        expect(message).not.toContain('{')
      }
    }
  })

  it('interpolates named parameters', () => {
    expect(interpolate('Page {{page}} of {{total}}', { page: 2, total: 5 })).toBe('Page 2 of 5')
  })

  it('falls back to the key for a missing message', () => {
    expect(translate('en', 'no.such.key')).toBe('no.such.key')
  })
})

describe('detectLanguage', () => {
  it('picks Russian for a ru locale and English otherwise', () => {
    expect(detectLanguage('ru-RU')).toBe('ru')
    expect(detectLanguage('en-GB')).toBe('en')
    expect(detectLanguage(undefined)).toBe('en')
  })
})
