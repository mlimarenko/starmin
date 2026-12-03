import { describe, expect, it, vi } from 'vitest'
import { useRemoteTable } from './remote-table'
import { tableSearch } from '@/lib/search-params'

describe('URL-backed table state', () => {
  it.each(['accounts', 'lists', 'queue', 'audit'] as const)(
    'resets pagination without discarding the other controls for %s',
    (resource) => {
      const next = vi.fn()
      const columns = [{ id: 'name', header: 'Name' }]
      const search = {
        q: 'needle',
        filters: '{"name":["Alpha"]}',
        sort_by: 'name',
        sort_direction: 'desc' as const,
        page: 7,
      }
      const controls = useRemoteTable(resource, columns, search, next)
      controls.onQ('new')
      expect(next).toHaveBeenLastCalledWith({ ...search, q: 'new', page: undefined })
      controls.onFilters({ name: ['Beta', 'Alpha'] })
      expect(next).toHaveBeenLastCalledWith({
        ...search,
        filters: '{"name":["Beta","Alpha"]}',
        page: undefined,
      })
      controls.onFilters({})
      expect(next.mock.calls.at(-1)![0].filters).toBeUndefined()
      controls.onSort(undefined)
      expect(next).toHaveBeenLastCalledWith({
        ...search,
        page: undefined,
        sort_by: undefined,
        sort_direction: undefined,
      })
      expect(controls.sort).toEqual({ column: 'name', direction: 'desc' })
    },
  )
  it('preserves search, sort and filters after URL serialization and reload', () => {
    const encoded = new URLSearchParams({
      q: 'СОРТИРОВКА & bytes',
      filters: '{"description":["","Сортировка"]}',
      sort_by: 'description',
      sort_direction: 'desc',
      page: '3',
    })
    const state = tableSearch(Object.fromEntries(encoded))
    const controls = useRemoteTable(
      'accounts',
      [{ id: 'description', header: 'Name' }],
      state,
      vi.fn(),
    )
    expect(controls.q).toBe('СОРТИРОВКА & bytes')
    expect(controls.filters).toEqual({ description: ['', 'Сортировка'] })
    expect(controls.sort).toEqual({ column: 'description', direction: 'desc' })
    expect(state.page).toBe(3)
  })
})
