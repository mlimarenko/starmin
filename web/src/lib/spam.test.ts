import { describe, expect, it } from 'vitest'

import {
  formatMsAsMinutes,
  parseMinutesToMs,
  parseSpamScore,
  ruleDraft,
  rulePatch,
  validExpression,
} from './spam'
import type { SpamRule } from '@/api/endpoints'

describe('rulePatch', () => {
  const rule: SpamRule = {
    id: 'example',
    name: 'EXAMPLE',
    kind: 'Header',
    description: 'Example',
    priority: 500,
    enable: true,
    condition: null,
  }
  it('only submits changed editable properties and clears descriptions with null', () => {
    expect(rulePatch(rule, ruleDraft(rule))).toEqual({})
    expect(rulePatch(rule, { ...ruleDraft(rule), enable: false })).toEqual({ enable: false })
    expect(rulePatch(rule, { ...ruleDraft(rule), description: '' })).toEqual({ description: null })
    expect(rulePatch(rule, { ...ruleDraft(rule), priority: '-99999' })).toEqual({
      priority: -99999,
    })
    expect(rulePatch(rule, { ...ruleDraft(rule), priority: '99999' })).toEqual({ priority: 99999 })
  })
  it('rejects invalid integer priorities', () => {
    for (const priority of ['', ' ', '0.5', '100000', '-100000', 'NaN']) {
      expect(rulePatch(rule, { ...ruleDraft(rule), priority })).toBeNull()
    }
  })
  it('rebases untouched fields while retaining explicit dirty fields', () => {
    const fresh = { ...rule, enable: false, priority: 700 }
    expect(rulePatch(fresh, { description: 'Unsaved A' })).toEqual({ description: 'Unsaved A' })
    expect(rulePatch(fresh, {})).toEqual({})
    expect(rulePatch(fresh, { description: 'Unsaved A', enable: true, priority: '500' })).toEqual({
      description: 'Unsaved A',
      enable: true,
      priority: 500,
    })
  })
  it('only submits an explicitly edited condition and retains branch ordering', () => {
    const absent = { ...rule, condition: undefined }
    expect(rulePatch(absent, ruleDraft(absent))).toEqual({})
    const condition = {
      branches: [{ condition: 'score > 5', value: "'CUSTOM_TAG'" }],
      otherwise: 'false',
    }
    expect(rulePatch(rule, { condition })).toEqual({ condition })
    expect(rulePatch({ ...rule, condition }, { description: 'Only description' })).toEqual({
      description: 'Only description',
    })
    expect(rulePatch({ ...rule, condition }, { condition })).toEqual({})
    expect(rulePatch({ ...rule, condition }, { condition: null })).toBeNull()
    expect(rulePatch(rule, { condition: { ...condition, otherwise: ' ' } })).toBeNull()
  })
})

describe('native expression bounds', () => {
  it('bounds bytes rather than characters and never treats missing results as false', () => {
    expect(validExpression({ branches: [], otherwise: 'false' })).toBe(true)
    expect(validExpression({ branches: [], otherwise: 'а'.repeat(4097) })).toBe(false)
    expect(validExpression({ branches: [], otherwise: '\0' })).toBe(false)
    expect(
      validExpression({ branches: [{ condition: 'true', value: '' }], otherwise: 'false' }),
    ).toBe(false)
    expect(
      validExpression({
        branches: Array.from({ length: 65 }, () => ({ condition: 'true', value: 'false' })),
        otherwise: 'false',
      }),
    ).toBe(false)
  })
})

describe('parseSpamScore', () => {
  it('rejects blank score fields instead of silently disabling a threshold with zero', () => {
    expect(parseSpamScore('')).toBeNull()
    expect(parseSpamScore('   ')).toBeNull()
  })

  it('accepts explicit zero and the native bounds, but not invalid or non-finite values', () => {
    for (const value of ['0', ' -100 ', '100', '5.25']) {
      expect(parseSpamScore(value)).toBe(Number(value))
    }
    for (const value of ['-101', '101', 'NaN', 'Infinity', '5points']) {
      expect(parseSpamScore(value)).toBeNull()
    }
  })
})

describe('parseMinutesToMs', () => {
  it('converts minutes to milliseconds', () => {
    expect(parseMinutesToMs('5')).toBe(300_000)
    expect(parseMinutesToMs(' 1.5 ')).toBe(90_000)
  })

  it('treats an empty field as grey-listing disabled', () => {
    expect(parseMinutesToMs('')).toBeNull()
    expect(parseMinutesToMs('   ')).toBeNull()
  })

  it('rejects zero, negatives and non-numbers', () => {
    expect(parseMinutesToMs('0')).toBeUndefined()
    expect(parseMinutesToMs('-5')).toBeUndefined()
    expect(parseMinutesToMs('soon')).toBeUndefined()
  })

  it('rejects duration conversion overflow and values that round to zero', () => {
    expect(parseMinutesToMs('1e308')).toBeUndefined()
    expect(parseMinutesToMs('1000000000000')).toBeUndefined()
    expect(parseMinutesToMs('0.000000001')).toBeUndefined()
  })
})

describe('formatMsAsMinutes', () => {
  it('renders stored milliseconds as minutes and null as empty', () => {
    expect(formatMsAsMinutes(300_000)).toBe('5')
    expect(formatMsAsMinutes(null)).toBe('')
  })
})
