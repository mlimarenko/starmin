// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mailLayoutStorage } from './mail-layout-storage'

afterEach(() => {
  localStorage.clear()
  vi.restoreAllMocks()
})

describe('mail layout browser storage', () => {
  it('keeps a valid layout without storing mail data', () => {
    const layout = JSON.stringify({ 'mail-folders': 20, 'mail-messages': 30, 'mail-reader': 50 })
    mailLayoutStorage.setItem('layout', layout)
    expect(mailLayoutStorage.getItem('layout')).toBe(layout)
  })
  it.each([
    'null',
    '{}',
    '[]',
    'broken',
    '{"mail-folders":-1,"mail-messages":51,"mail-reader":50}',
    '{"mail-folders":20,"mail-messages":30,"mail-reader":40}',
    '{"mail-folders":"20","mail-messages":30,"mail-reader":50}',
    '{"mail-folders":20,"mail-messages":30,"mail-reader":50,"other":0}',
  ])('ignores invalid saved sizes: %s', (raw) => {
    localStorage.setItem('layout', raw)
    expect(mailLayoutStorage.getItem('layout')).toBeNull()
  })
  it('does not block mail when storage is denied or full', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('denied')
    })
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('full')
    })
    expect(mailLayoutStorage.getItem('layout')).toBeNull()
    expect(() => mailLayoutStorage.setItem('layout', '{}')).not.toThrow()
  })
})
