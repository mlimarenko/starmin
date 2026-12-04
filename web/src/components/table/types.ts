import type { ReactNode } from 'react'
import type { TableFacetOption } from '@/api/generated/types.gen'

export type { TableFacetOption } from '@/api/generated/types.gen'
interface TableSort {
  column: string
  direction: 'asc' | 'desc'
}
type TableFilters = Record<string, string[]>
export interface ColumnDef<T> {
  id: string
  header: string
  dataType?: 'string' | 'number' | 'boolean' | 'date' | 'string-array'
  accessor?: (item: T) => unknown
  filterLabel?: (value: string) => string
  cell?: (item: T) => ReactNode
  className?: string
}
export interface TableState {
  q: string
  sort?: TableSort
  filters: TableFilters
}
export interface TableControls<T> extends TableState {
  columns: ColumnDef<T>[]
  onQ: (value: string) => void
  onSort: (value?: TableSort) => void
  onFilters: (value: TableFilters) => void
  onReset: () => void
  resource?:
    | 'accounts'
    | 'lists'
    | 'queue'
    | 'audit'
    | 'native-groups'
    | 'native-resources'
    | 'native-roles'
    | 'native-oauth-clients'
  facets?: (column: ColumnDef<T>) => TableFacetOption[]
}
