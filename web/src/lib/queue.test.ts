import { describe, expect, it } from 'vitest'

import { isCancelableRecipient } from './queue'

describe('isCancelableRecipient', () => {
  it('allows recipients still waiting for delivery', () => {
    expect(isCancelableRecipient('scheduled')).toBe(true)
    expect(isCancelableRecipient('temporary_failure')).toBe(true)
  })

  it('refuses recipients whose delivery has finished', () => {
    expect(isCancelableRecipient('completed')).toBe(false)
    expect(isCancelableRecipient('permanent_failure')).toBe(false)
    expect(isCancelableRecipient('unknown')).toBe(false)
  })
})
