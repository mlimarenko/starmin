import { describe, expect, it } from 'vitest'

import { isAllSelected, isSomeSelected, selectAllOnPage, toggleSelection } from './row-selection'

const page = ['a', 'b', 'c']

describe('toggleSelection', () => {
  it('adds and removes one id', () => {
    const added = toggleSelection(new Set(), 'a')
    expect([...added]).toEqual(['a'])
    const removed = toggleSelection(added, 'a')
    expect(removed.size).toBe(0)
  })

  it('does not mutate the input set', () => {
    const input = new Set(['a'])
    toggleSelection(input, 'b')
    expect([...input]).toEqual(['a'])
  })

  it('adds another row without truncating the existing selection', () => {
    const full = new Set(['a', 'b'])
    expect([...toggleSelection(full, 'c')]).toEqual(['a', 'b', 'c'])
    expect([...toggleSelection(full, 'a')]).toEqual(['b'])
  })
})

describe('selectAllOnPage', () => {
  it('retains all 1091 selected rows across large pages without a total cap', () => {
    const ids = Array.from({ length: 1091 }, (_, index) => `row-${index}`)
    const first = selectAllOnPage(new Set(), ids.slice(0, 500))
    const all = selectAllOnPage(first, ids.slice(500))
    expect(all.size).toBe(1091)
    expect([...all]).toEqual(ids)
    expect(toggleSelection(all, 'another').size).toBe(1092)
  })
  it('adds every id of the page', () => {
    expect([...selectAllOnPage(new Set(), page)]).toEqual(page)
  })

  it('retains off-page rows when selecting the entire page', () => {
    expect([...selectAllOnPage(new Set(['off-page']), page)]).toEqual(['off-page', ...page])
  })

  it('keeps a previously selected id of the same page', () => {
    expect([...selectAllOnPage(new Set(['c']), page)].sort()).toEqual(['a', 'b', 'c'])
  })
})

describe('isAllSelected / isSomeSelected', () => {
  it('treats an empty page as nothing selected', () => {
    expect(isAllSelected(new Set(), [])).toBe(false)
    expect(isSomeSelected(new Set(), [])).toBe(false)
  })

  it('distinguishes full, partial and empty selection', () => {
    expect(isAllSelected(new Set(['a', 'b', 'c']), page)).toBe(true)
    expect(isSomeSelected(new Set(['a', 'b', 'c']), page)).toBe(false)
    expect(isAllSelected(new Set(['a']), page)).toBe(false)
    expect(isSomeSelected(new Set(['a']), page)).toBe(true)
    expect(isSomeSelected(new Set(['x']), page)).toBe(false)
  })

  it('ignores ids that are not on the page', () => {
    expect(isAllSelected(new Set(['a', 'b', 'c', 'x']), page)).toBe(true)
  })
})
