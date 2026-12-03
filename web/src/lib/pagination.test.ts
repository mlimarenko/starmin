import { describe, expect, it } from 'vitest'
import { MAIL_PAGE_SIZES, pageButtons, pageSize } from './pagination'
import { tableSearch, tableSelectionScope } from './search-params'

describe('table search and pagination', () => {
  it('keeps validated page sizes in URL controls, with native mail/audit bounds', () => {
    for (const size of [25, 50, 100, 250, 500])
      expect(tableSearch({ per_page: String(size) }).per_page).toBe(size)
    expect(tableSearch({ per_page: '200' }, MAIL_PAGE_SIZES).per_page).toBe(200)
    for (const size of [0, -1, 1.5, 1e9, 'abc', null]) expect(pageSize(size)).toBe(25)
    expect(pageSize(500, MAIL_PAGE_SIZES)).toBe(25)
  })

  it('excludes paging and sorting from scope, but includes search and normalized filters', () => {
    const original = {
      q: 'hello',
      filters: JSON.stringify({ locked: ['true'], domain: ['example.org', 'example.com'] }),
    }
    const rearranged = {
      ...original,
      page: 3,
      per_page: 100,
      sort_by: 'email',
      filters: JSON.stringify({ domain: ['example.com', 'example.org'], locked: ['true'] }),
    }
    expect(tableSelectionScope(original)).toBe(tableSelectionScope(rearranged))
    expect(tableSelectionScope({ ...original, q: 'other' })).not.toBe(tableSelectionScope(original))
    expect(tableSelectionScope({ ...original, filters: undefined })).not.toBe(
      tableSelectionScope(original),
    )
  })

  it('bounds the numbered window, includes its ends, and does not leave single-page gaps', () => {
    expect(pageButtons(0, 0)).toEqual([])
    expect(pageButtons(0, 7)).toEqual([0, 1, 2, 3, 4, 5, 6])
    expect(pageButtons(0, 100)).toEqual([0, 1, 2, 3, 'end-gap', 99])
    expect(pageButtons(50, 100)).toEqual([0, 'start-gap', 49, 50, 51, 'end-gap', 99])
    expect(pageButtons(99, 100)).toEqual([0, 'start-gap', 96, 97, 98, 99])
  })
})
