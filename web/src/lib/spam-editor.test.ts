import { describe, expect, it } from 'vitest'

import { editorPatch, editorValues } from './spam-editor'
import type { SpamField } from './spam-editor'

type Example = {
  enabled: boolean
  count: number
  duration: number | null
  description: string | null
  types: string[]
}
const fields = [
  { key: 'enabled', label: '', control: 'boolean' },
  { key: 'count', label: '', control: 'number', integer: true, min: 1, max: 100 },
  {
    key: 'duration',
    label: '',
    control: 'number',
    integer: true,
    nullable: true,
    min: 1,
    scale: 60_000,
  },
  { key: 'description', label: '', control: 'nullable-text' },
  { key: 'types', label: '', control: 'strings' },
] as const satisfies readonly SpamField<Example>[]

describe('spam editor patches', () => {
  it('writes only dirty fields and distinguishes clear from omission', () => {
    expect(editorPatch(fields, {})).toEqual({})
    expect(editorPatch(fields, { enabled: false })).toEqual({ enabled: false })
    expect(editorPatch(fields, { description: '', duration: '', types: '' })).toEqual({
      description: null,
      duration: null,
      types: [],
    })
  })
  it('converts durations and rejects blank, non-finite and overflowing numbers', () => {
    expect(editorPatch(fields, { duration: '1.5' })).toEqual({ duration: 90_000 })
    for (const count of ['', ' ', '0', '101', '1.5', 'NaN', 'Infinity'])
      expect(editorPatch(fields, { count })).toBeNull()
    expect(editorPatch(fields, { duration: '1e308' })).toBeNull()
    expect(editorPatch(fields, { duration: '100000000000000' })).toBeNull()
  })
  it('formats values without treating documented defaults as a server write', () => {
    const value: Example = {
      enabled: true,
      count: 2,
      duration: 30_000,
      description: null,
      types: ['text/plain', 'application/pdf'],
    }
    expect(editorValues(value, fields)).toEqual({
      enabled: true,
      count: '2',
      duration: '0.5',
      description: '',
      types: 'text/plain\napplication/pdf',
    })
    expect(editorPatch(fields, { types: 'text/plain, application/pdf\ntext/plain' })).toEqual({
      types: ['text/plain', 'application/pdf'],
    })
  })
})
