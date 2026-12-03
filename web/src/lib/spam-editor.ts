import type { SpamExpression } from '@/api/endpoints'

import { validExpression } from './spam'

/** This catalogue selects UI fields, never native object names or arbitrary properties. */
export type SpamField<T> = {
  key: keyof T & string
  label: string
  immutable?: boolean
  hint?: string
  when?: { key: keyof T & string; equals: string | readonly string[] }
} & (
  | { control: 'text' | 'nullable-text' | 'strings'; maxLength?: number }
  | {
      control: 'number'
      min?: number
      max?: number
      integer?: boolean
      nullable?: boolean
      scale?: number
    }
  | { control: 'boolean' | 'expression' }
  | { control: 'select'; options: readonly { value: string; label: string }[] }
)

export type SpamDraft = Record<string, string | boolean | SpamExpression>

export function editorValues<T extends object>(
  values: T,
  fields: readonly SpamField<T>[],
): SpamDraft {
  return Object.fromEntries(
    fields.map((field) => {
      const value = values[field.key]
      if (field.control === 'boolean') return [field.key, value === true]
      if (field.control === 'expression')
        return [field.key, value ?? { branches: [], otherwise: 'false' }]
      if (field.control === 'strings')
        return [field.key, Array.isArray(value) ? value.join('\n') : '']
      if (field.control === 'number')
        return [field.key, value == null ? '' : String(Number(value) / (field.scale ?? 1))]
      return [field.key, value == null ? '' : String(value)]
    }),
  ) as SpamDraft
}

/** Only touched fields become a patch. Refreshes cannot turn an untouched value into a write. */
export function editorPatch<T extends object>(
  fields: readonly SpamField<T>[],
  draft: SpamDraft,
): Partial<T> | null {
  const entries: [string, unknown][] = []
  for (const field of fields) {
    if (!Object.hasOwn(draft, field.key)) continue
    const raw = draft[field.key]
    switch (field.control) {
      case 'boolean':
        if (typeof raw !== 'boolean') return null
        entries.push([field.key, raw])
        break
      case 'expression':
        if (typeof raw !== 'object' || !validExpression(raw)) return null
        entries.push([field.key, raw])
        break
      case 'number': {
        if (typeof raw !== 'string') return null
        if (!raw.trim()) {
          if (!field.nullable) return null
          entries.push([field.key, null])
          break
        }
        const value = Number(raw) * (field.scale ?? 1)
        if (
          !Number.isFinite(value) ||
          (field.integer && !Number.isSafeInteger(value)) ||
          (field.min !== undefined && value < field.min) ||
          (field.max !== undefined && value > field.max)
        )
          return null
        entries.push([field.key, value])
        break
      }
      case 'select':
        if (typeof raw !== 'string' || !field.options.some((option) => option.value === raw))
          return null
        entries.push([field.key, raw])
        break
      case 'strings':
        if (typeof raw !== 'string') return null
        entries.push([
          field.key,
          [
            ...new Set(
              raw
                .split(/\s*[,\n]\s*/)
                .map((item) => item.trim())
                .filter(Boolean),
            ),
          ],
        ])
        break
      case 'text':
      case 'nullable-text':
        if (
          typeof raw !== 'string' ||
          raw.includes('\0') ||
          new TextEncoder().encode(raw).length > (field.maxLength ?? 4096)
        )
          return null
        if (field.control === 'text' && !raw.trim()) return null
        entries.push([
          field.key,
          raw.trim() === '' && field.control === 'nullable-text' ? null : raw.trim(),
        ])
        break
    }
  }
  return Object.fromEntries(entries) as Partial<T>
}
