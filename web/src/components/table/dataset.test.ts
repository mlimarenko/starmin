import { describe, expect, it } from 'vitest'
import { compareValues, filterAndSortLocalDataset, computeLocalColumnFacets } from './dataset'
import type { ColumnDef, TableState } from './types'

describe('compareValues', () => {
  it('does not coerce text identifiers into numbers', () => {
    expect(compareValues('10', '2', 'asc', 'string')).toBeLessThan(0)
    expect(compareValues('10', '2', 'asc', 'number')).toBeGreaterThan(0)
  })
  it('handles numeric sorting (2 vs 10)', () => {
    expect(compareValues(2, 10, 'asc')).toBeLessThan(0)
    expect(compareValues(10, 2, 'asc')).toBeGreaterThan(0)
    expect(compareValues(2, 10, 'desc')).toBeGreaterThan(0)
    expect(compareValues(10, 2, 'desc')).toBeLessThan(0)
  })

  it('handles string numbers as numeric (e.g. "2" vs "10")', () => {
    expect(compareValues('2', '10', 'asc', 'number')).toBeLessThan(0)
    expect(compareValues('10', '2', 'asc', 'number')).toBeGreaterThan(0)
  })

  it('handles date sorting', () => {
    const d1 = '2026-01-01T00:00:00Z'
    const d2 = '2026-05-01T00:00:00Z'
    expect(compareValues(d1, d2, 'asc')).toBeLessThan(0)
    expect(compareValues(d2, d1, 'asc')).toBeGreaterThan(0)
    expect(compareValues(d1, d2, 'desc')).toBeGreaterThan(0)
  })

  it('keeps nulls last in both directions', () => {
    expect(compareValues(null, 5, 'asc')).toBeGreaterThan(0)
    expect(compareValues(5, null, 'asc')).toBeLessThan(0)

    expect(compareValues(null, 5, 'desc')).toBeGreaterThan(0)
    expect(compareValues(5, null, 'desc')).toBeLessThan(0)

    expect(compareValues(null, undefined, 'asc')).toBe(0)
    expect(compareValues('', null, 'desc')).toBe(0)
  })

  it('distinguishes 0 from null', () => {
    expect(compareValues(0, null, 'asc')).toBeLessThan(0)
    expect(compareValues(null, 0, 'asc')).toBeGreaterThan(0)
    expect(compareValues(0, null, 'desc')).toBeLessThan(0)
    expect(compareValues(null, 0, 'desc')).toBeGreaterThan(0)
  })
})

describe('global search representations', () => {
  it('searches both raw column values and their translated labels', () => {
    const rows = [
      { kind: 'Reject', description: 'Сортировка' },
      { kind: 'Score', description: 'Alpha' },
    ]
    const columns = [
      {
        id: 'kind',
        header: 'Action',
        filterLabel: (value: string) => (value === 'Reject' ? 'Отклонить' : 'Оценка'),
      },
      { id: 'description', header: 'Name' },
    ]
    for (const q of ['REJECT', 'ОТКЛОНИТЬ', 'СОРТИРОВКА']) {
      expect(filterAndSortLocalDataset(rows, columns, { q, filters: {} })).toEqual([rows[0]])
    }
    expect(
      filterAndSortLocalDataset(rows, columns, { q: 'Сортировка', filters: { kind: ['Score'] } }),
    ).toEqual([])
  })
})

describe('filterAndSortLocalDataset', () => {
  interface Row {
    id: string
    name: string
    tags: string[]
    count: number
    enabled: boolean
    created: string | null
  }

  const columns: ColumnDef<Row>[] = [
    { id: 'name', header: 'Name', dataType: 'string' },
    { id: 'tags', header: 'Tags', dataType: 'string-array' },
    { id: 'count', header: 'Count', dataType: 'number' },
    { id: 'enabled', header: 'Enabled', dataType: 'boolean' },
    { id: 'created', header: 'Created', dataType: 'date' },
  ]

  const items: Row[] = [
    {
      id: '1',
      name: 'Alpha',
      tags: ['work', 'urgent'],
      count: 10,
      enabled: true,
      created: '2026-03-01',
    },
    { id: '2', name: 'Beta', tags: ['home'], count: 2, enabled: false, created: '2026-01-01' },
    { id: '3', name: 'Gamma', tags: ['work'], count: 5, enabled: true, created: null },
    { id: '4', name: 'Delta', tags: [], count: 0, enabled: false, created: '2026-02-01' },
  ]

  it('filters by multiple fields using global q', () => {
    const res = filterAndSortLocalDataset(items, columns, { q: 'urgent', filters: {} })
    expect(res.map((r) => r.id)).toEqual(['1'])

    const res2 = filterAndSortLocalDataset(items, columns, { q: 'work', filters: {} })
    expect(res2.map((r) => r.id)).toEqual(['1', '3'])
  })

  it('filters with AND between columns and OR within columns', () => {
    // tags is 'home' OR 'work', AND enabled is 'true'
    const state: TableState = {
      q: '',
      filters: {
        tags: ['home', 'work'],
        enabled: ['true'],
      },
    }
    const res = filterAndSortLocalDataset(items, columns, state)
    // '1' (work, true) and '3' (work, true) match. '2' (home, false) fails enabled.
    expect(res.map((r) => r.id)).toEqual(['1', '3'])
  })

  it('sorts stably with 2 vs 10 and nulls last', () => {
    const asc = filterAndSortLocalDataset(items, columns, {
      q: '',
      filters: {},
      sort: { column: 'count', direction: 'asc' },
    })
    expect(asc.map((r) => r.count)).toEqual([0, 2, 5, 10])

    const desc = filterAndSortLocalDataset(items, columns, {
      q: '',
      filters: {},
      sort: { column: 'count', direction: 'desc' },
    })
    expect(desc.map((r) => r.count)).toEqual([10, 5, 2, 0])

    const createdAsc = filterAndSortLocalDataset(items, columns, {
      q: '',
      filters: {},
      sort: { column: 'created', direction: 'asc' },
    })
    expect(createdAsc.map((r) => r.id)).toEqual(['2', '4', '1', '3']) // 3 has null, so last

    const createdDesc = filterAndSortLocalDataset(items, columns, {
      q: '',
      filters: {},
      sort: { column: 'created', direction: 'desc' },
    })
    expect(createdDesc.map((r) => r.id)).toEqual(['1', '4', '2', '3']) // 3 has null, so last even in desc
  })

  it('computes facets correctly excluding own column filter', () => {
    const state: TableState = {
      q: '',
      filters: {
        enabled: ['true'],
        tags: ['work'],
      },
    }

    // When querying facets for 'tags', enabled='true' is applied, but tags='work' is ignored
    const facets = computeLocalColumnFacets(items, columns[1], columns, state)
    // Among enabled=true (Alpha: tags=['work', 'urgent'], Gamma: tags=['work']):
    // 'work': 2, 'urgent': 1
    expect(facets).toEqual([
      { value: 'urgent', count: 1 },
      { value: 'work', count: 2 },
    ])
  })
})
