import { useMemo, useState, type ReactNode } from 'react'
import { useInfiniteQuery, type UseQueryResult } from '@tanstack/react-query'
import { ArrowDown, ArrowUp, ArrowUpDown, Filter, RotateCcw, X } from 'lucide-react'
import * as api from '@/api/endpoints'
import { ErrorState, LoadingState } from '@/components/data-state'
import { TableBulkActions } from '@/components/table-bulk-actions'
import { SearchInput } from '@/components/search-input'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { useI18n } from '@/i18n/provider'
import { computeLocalColumnFacets, filterAndSortLocalDataset } from './dataset'
import type { ColumnDef, TableControls, TableState } from './types'
import { downloadCsv, generateCsv } from '@/lib/csv-export'
import { useRowSelection, type RowSelection } from '@/lib/row-selection'
import { tableSelectionScope } from '@/lib/search-params'
import { DEFAULT_PAGE_SIZE } from '@/lib/pagination'
import { Pagination } from '@/components/pagination'
import { TableScroll } from '@/components/table-scroll'

const facetLoaders = {
  accounts: api.accountFacets,
  lists: api.listFacets,
  queue: api.queueFacets,
  audit: api.auditFacets,
}

function updateFilter<T>(controls: TableControls<T>, column: string, value: string) {
  const values = controls.filters[column] ?? []
  const next = values.includes(value) ? values.filter((v) => v !== value) : [...values, value]
  const filters = { ...controls.filters }
  if (next.length) filters[column] = next
  else delete filters[column]
  controls.onFilters(filters)
}

function ColumnFilter<T>({
  column,
  controls,
}: {
  column: ColumnDef<T>
  controls: TableControls<T>
}) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const [search, setSearch] = useState('')
  const remote = useInfiniteQuery({
    queryKey: [
      controls.resource ?? 'local-table',
      'facets',
      controls.q,
      controls.filters,
      column.id,
      search,
    ],
    enabled: open && controls.resource !== undefined,
    initialPageParam: 0,
    queryFn: ({ pageParam }) =>
      facetLoaders[controls.resource!]({
        column: column.id,
        q: controls.q || undefined,
        filters: JSON.stringify(controls.filters),
        search: search || undefined,
        page: pageParam,
        per_page: 50,
      }),
    getNextPageParam: (last, pages) =>
      pages.reduce((n, page) => n + page.items.length, 0) < last.total ? pages.length : undefined,
    retry: false,
  })
  const label = (value: string) =>
    value === ''
      ? t('common.emptyValue')
      : column.filterLabel
        ? column.filterLabel(value)
        : column.dataType === 'boolean'
          ? t(value === 'true' ? 'common.yes' : 'common.no')
          : value
  const options = controls.resource
    ? (remote.data?.pages.flatMap((page) => page.items) ?? [])
    : (controls.facets?.(column) ?? []).filter(
        (option) =>
          label(option.value).toLowerCase().includes(search.toLowerCase()) ||
          option.value.toLowerCase().includes(search.toLowerCase()),
      )
  const selected = controls.filters[column.id] ?? []
  const missing = selected.filter((value) => !options.some((option) => option.value === value))
  const filterName = `${t('common.filter')}: ${column.header}`
  return (
    <Popover
      open={open}
      onOpenChange={(value) => {
        setOpen(value)
        if (!value) setSearch('')
      }}
    >
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="icon-xs"
          aria-label={filterName}
          className={selected.length ? 'text-primary' : ''}
        >
          <Filter className="size-3.5" aria-hidden />
          {selected.length ? <span className="text-xs">{selected.length}</span> : null}
        </Button>
      </PopoverTrigger>
      <PopoverContent
        aria-label={filterName}
        align="start"
        collisionPadding={8}
        className="flex w-72 max-w-[calc(100vw-2rem)] flex-col gap-2"
      >
        <strong className="text-sm">{column.header}</strong>
        <Input
          aria-label={`${t('common.filterSearch')}: ${column.header}`}
          placeholder={t('common.filterSearch')}
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        {controls.resource && remote.isError ? (
          <ErrorState error={remote.error} onRetry={() => void remote.refetch()} />
        ) : (
          <div className="flex max-h-60 flex-col gap-1 overflow-y-auto">
            {[...missing.map((value) => ({ value, count: null })), ...options].map((option) => (
              <Label
                key={option.value}
                className="flex min-w-0 items-center gap-2 rounded-md p-1.5 font-normal"
              >
                <Checkbox
                  checked={selected.includes(option.value)}
                  onCheckedChange={() => updateFilter(controls, column.id, option.value)}
                />
                <span className="min-w-0 flex-1 break-words">{label(option.value)}</span>
                <span className="text-muted-foreground tabular-nums">{option.count ?? '—'}</span>
              </Label>
            ))}
            {controls.resource && remote.isPending ? (
              <p>{t('common.loading')}</p>
            ) : !options.length && !missing.length ? (
              <p className="text-sm text-muted-foreground">{t('common.noOptions')}</p>
            ) : null}
          </div>
        )}
        {controls.resource && remote.hasNextPage ? (
          <Button
            variant="outline"
            size="sm"
            disabled={remote.isFetchingNextPage}
            onClick={() => void remote.fetchNextPage()}
          >
            {t('common.loadMore')}
          </Button>
        ) : null}
        {selected.length ? (
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              const filters = { ...controls.filters }
              delete filters[column.id]
              controls.onFilters(filters)
            }}
          >
            {t('common.clear')}
          </Button>
        ) : null}
      </PopoverContent>
    </Popover>
  )
}

export function TableToolbar<T>({ controls }: { controls: TableControls<T> }) {
  const { t } = useI18n()
  const filtersName = t('common.filters')
  const active =
    controls.q || controls.sort || Object.values(controls.filters).some((values) => values.length)
  return (
    <div data-slot="table-toolbar" className="flex shrink-0 flex-wrap items-center gap-2">
      <SearchInput
        value={controls.q}
        onChange={controls.onQ}
        placeholder={t('common.search')}
        className="w-full sm:w-72"
      />
      <Popover>
        <PopoverTrigger asChild>
          <Button variant="outline" size="sm">
            <Filter className="size-4" aria-hidden />
            {filtersName}
          </Button>
        </PopoverTrigger>
        <PopoverContent
          aria-label={filtersName}
          className="flex w-80 max-w-[calc(100vw-2rem)] flex-col gap-1"
        >
          {controls.columns.map((column) => (
            <div key={column.id} className="flex items-center justify-between gap-2">
              <span className="text-sm">{column.header}</span>
              <div className="flex items-center gap-1">
                <SortButton column={column} controls={controls} iconOnly />
                <ColumnFilter column={column} controls={controls} />
              </div>
            </div>
          ))}
        </PopoverContent>
      </Popover>
      {controls.sort ? (
        <Button
          variant="secondary"
          size="sm"
          onClick={() => controls.onSort(undefined)}
          aria-label={t('common.sortClear')}
        >
          {controls.columns.find((column) => column.id === controls.sort?.column)?.header}
          {controls.sort.direction === 'asc' ? (
            <ArrowUp className="size-3.5" aria-hidden />
          ) : (
            <ArrowDown className="size-3.5" aria-hidden />
          )}
          <X className="size-3.5" aria-hidden />
        </Button>
      ) : null}
      {controls.columns
        .filter((column) => controls.filters[column.id]?.length)
        .map((column) => (
          <Button
            key={column.id}
            variant="secondary"
            size="sm"
            onClick={() => {
              const filters = { ...controls.filters }
              delete filters[column.id]
              controls.onFilters(filters)
            }}
            aria-label={`${t('common.clear')}: ${column.header}`}
          >
            {column.header} ({controls.filters[column.id].length})
            <X className="size-3.5" aria-hidden />
          </Button>
        ))}
      {active ? (
        <Button variant="ghost" size="sm" onClick={controls.onReset}>
          <RotateCcw className="size-4" aria-hidden />
          {t('common.resetFilters')}
        </Button>
      ) : null}
    </div>
  )
}

function SortButton<T>({
  column,
  controls,
  iconOnly = false,
}: {
  column: ColumnDef<T>
  controls: TableControls<T>
  iconOnly?: boolean
}) {
  const { t } = useI18n()
  const direction = controls.sort?.column === column.id ? controls.sort.direction : undefined
  const Icon = direction === 'asc' ? ArrowUp : direction === 'desc' ? ArrowDown : ArrowUpDown
  const next = !direction ? 'asc' : direction === 'asc' ? 'desc' : undefined
  return (
    <Button
      variant="ghost"
      size="sm"
      className="h-auto min-h-7 justify-start gap-1 px-1 text-inherit"
      aria-label={`${column.header}: ${t(next === 'asc' ? 'common.sortAsc' : next === 'desc' ? 'common.sortDesc' : 'common.sortClear')}`}
      onClick={() => controls.onSort(next ? { column: column.id, direction: next } : undefined)}
    >
      {!iconOnly ? column.header : null}
      <Icon className="size-3.5 shrink-0" aria-hidden />
    </Button>
  )
}

export function TableColumnHead<T>({
  column,
  controls,
  className,
}: {
  column: ColumnDef<T>
  controls: TableControls<T>
  className?: string
}) {
  const direction = controls.sort?.column === column.id ? controls.sort.direction : undefined
  return (
    <TableHead
      className={className ?? column.className}
      aria-sort={direction === 'asc' ? 'ascending' : direction === 'desc' ? 'descending' : 'none'}
    >
      <div className="flex items-center gap-1">
        <SortButton column={column} controls={controls} />
        <ColumnFilter column={column} controls={controls} />
      </div>
    </TableHead>
  )
}

export function LocalDataTable<T>({
  data,
  columns,
  rowKey,
  emptyMessage,
  selectable = false,
  exportFilename = 'export',
  renderActions,
}: {
  data: readonly T[]
  columns: ColumnDef<T>[]
  rowKey: (row: T) => string
  emptyMessage?: string
  selectable?: boolean
  exportFilename?: string
  renderActions?: (row: T) => ReactNode
}) {
  const { t } = useI18n()
  const [state, setState] = useState<TableState>({ q: '', filters: {} })
  const [page, setPage] = useState(0)
  const [perPage, setPerPage] = useState<number>(DEFAULT_PAGE_SIZE)
  const onQ = (q: string) => {
    setPage(0)
    setState((previous) => ({ ...previous, q }))
  }
  const onSort = (sort?: TableState['sort']) => {
    setPage(0)
    setState((previous) => ({ ...previous, sort }))
  }
  const onFilters = (filters: TableState['filters']) => {
    setPage(0)
    setState((previous) => ({ ...previous, filters }))
  }
  const onReset = () => {
    setPage(0)
    setState({ q: '', filters: {} })
  }

  const controls: TableControls<T> = {
    ...state,
    columns,
    onQ,
    onSort,
    onFilters,
    onReset,
    facets: (column) => computeLocalColumnFacets(data, column, columns, state),
  }

  const matching = useMemo(
    () => filterAndSortLocalDataset(data, columns, state),
    [data, columns, state],
  )
  const currentPage = Math.min(page, Math.max(0, Math.ceil(matching.length / perPage) - 1))
  const rows = matching.slice(currentPage * perPage, (currentPage + 1) * perPage)
  const selection = useRowSelection(
    tableSelectionScope({ q: state.q, filters: JSON.stringify(state.filters) }),
    rows,
    rowKey,
  )
  const selectedRows = selection.selectedRows

  const handleExportCsv = () => {
    const csvColumns = columns.map((col) => ({
      id: col.id,
      header: col.header,
      accessor: col.accessor
        ? (item: T) => col.accessor!(item)
        : (item: T) => (item as Record<string, unknown>)[col.id],
    }))
    const csvContent = generateCsv(selectedRows, csvColumns)
    downloadCsv(csvContent, exportFilename)
  }

  return (
    <div className="flex max-h-full min-h-0 min-w-0 flex-col gap-2">
      <TableToolbar controls={controls} />

      {selectable ? (
        <TableBulkActions
          targets={selection.selectedIds.map((id) => ({ id }))}
          actions={[]}
          pending={false}
          result={null}
          error={null}
          onClearResult={() => {}}
          onClearSelection={selection.clear}
          onExportCsv={handleExportCsv}
          exportLabel={t('common.exportCsv')}
          scopeHint={t('common.selectionScopeHint')}
        />
      ) : null}

      <TableScroll label={t('common.tableRegion')} className="flex-auto">
        <Table>
          <TableHeader>
            <TableRow>
              {selectable ? (
                <TableSelectionHead selection={selection} empty={!rows.length} />
              ) : null}
              {columns.map((column) => (
                <TableColumnHead key={column.id} column={column} controls={controls} />
              ))}
              {renderActions ? <TableHead>{t('common.actions')}</TableHead> : null}
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((row) => {
              const id = rowKey(row)
              return (
                <TableRow key={id}>
                  {selectable ? (
                    <TableSelectionCell selection={selection} id={id} label={id} />
                  ) : null}
                  {columns.map((column) => (
                    <TableCell key={column.id} className={column.className}>
                      {column.cell
                        ? column.cell(row)
                        : column.filterLabel
                          ? column.filterLabel(
                              String(
                                column.accessor
                                  ? (column.accessor(row) ?? '')
                                  : ((row as Record<string, unknown>)[column.id] ?? ''),
                              ),
                            )
                          : String(
                              column.accessor
                                ? (column.accessor(row) ?? '—')
                                : ((row as Record<string, unknown>)[column.id] ?? '—'),
                            )}
                    </TableCell>
                  ))}
                  {renderActions ? <TableCell>{renderActions(row)}</TableCell> : null}
                </TableRow>
              )
            })}
            {!rows.length ? (
              <TableRow>
                <TableCell
                  colSpan={columns.length + Number(selectable) + Number(Boolean(renderActions))}
                >
                  {data.length === 0 && emptyMessage ? emptyMessage : t('common.noOptions')}
                </TableCell>
              </TableRow>
            ) : null}
          </TableBody>
        </Table>
      </TableScroll>
      {data.length > DEFAULT_PAGE_SIZE ? (
        <Pagination
          page={currentPage}
          perPage={perPage}
          total={matching.length}
          onPage={setPage}
          onPerPage={(size) => {
            setPerPage(size)
            setPage(0)
          }}
        />
      ) : null}
    </div>
  )
}

export function TableSelectionHead({
  selection,
  disabled = false,
  empty = false,
}: {
  selection: RowSelection
  disabled?: boolean
  empty?: boolean
}) {
  const { t } = useI18n()
  return (
    <TableHead className="w-10">
      <Checkbox
        checked={selection.all ? true : selection.some ? 'indeterminate' : false}
        disabled={disabled || empty}
        onCheckedChange={(checked) => selection.selectAll(checked === true)}
        aria-label={t('common.selectAllRows')}
      />
    </TableHead>
  )
}

export function TableSelectionCell({
  selection,
  id,
  label,
  disabled = false,
}: {
  selection: RowSelection
  id: string
  label: string
  disabled?: boolean
}) {
  const { t } = useI18n()
  return (
    <TableCell>
      <Checkbox
        checked={selection.ids.has(id)}
        disabled={disabled}
        onCheckedChange={() => selection.toggle(id)}
        aria-label={t('common.selectRow', { label })}
      />
    </TableCell>
  )
}

export function TableEmptyRow({ columns }: { columns: number }) {
  const { t } = useI18n()
  return (
    <TableRow>
      <TableCell colSpan={columns} className="text-muted-foreground">
        {t('common.noOptions')}
      </TableCell>
    </TableRow>
  )
}

export function RemoteTableBody({
  query,
  columns,
  empty,
  loadingRows,
  children,
}: {
  query: Pick<UseQueryResult, 'error' | 'isError' | 'isLoading' | 'isPlaceholderData' | 'refetch'>
  columns: number
  empty: boolean
  loadingRows?: number
  children: ReactNode
}) {
  const loading = query.isLoading || query.isPlaceholderData
  return (
    <TableBody>
      {query.isError || loading ? (
        <TableRow>
          <TableCell colSpan={columns} className="whitespace-normal">
            {query.isError ? (
              <ErrorState error={query.error} onRetry={() => void query.refetch()} />
            ) : (
              <LoadingState rows={loadingRows} />
            )}
          </TableCell>
        </TableRow>
      ) : empty ? (
        <TableEmptyRow columns={columns} />
      ) : (
        children
      )}
    </TableBody>
  )
}
