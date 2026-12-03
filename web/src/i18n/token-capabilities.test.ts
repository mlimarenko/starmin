import { describe, expect, it } from 'vitest'

import type { Capability } from '@/api/generated/types.gen'
import en from './en.json'
import ru from './ru.json'

// The generated backend capability union, not another frontend permission matrix,
// makes newly added capabilities require a label in each catalogue at typecheck time.
const labels: Record<string, Record<Capability, string>> = {
  en: en.tokens.capabilities,
  ru: ru.tokens.capabilities,
}

describe('token permission labels', () => {
  it.each(Object.entries(labels))('has readable permission labels in %s', (_, catalogue) => {
    for (const [id, label] of Object.entries(catalogue)) {
      expect(label).not.toBe(id)
      expect(label.trim().length).toBeGreaterThan(0)
    }
  })
})
