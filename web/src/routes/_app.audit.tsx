import { useState } from 'react'

import { createFileRoute } from '@tanstack/react-router'
import { ChevronDown, ChevronRight } from 'lucide-react'

import type { AuditEntry } from '@/api/endpoints'
import { useAudit } from '@/api/queries'
import { currentTablePage, useRemoteTable } from '@/components/table/remote-table'
import { Pagination } from '@/components/pagination'
import {
  RemoteTableBody,
  TableColumnHead,
  TableSelectionHead,
  TableSelectionCell,
  TableToolbar,
} from '@/components/table/controls'
import { TableBulkActions } from '@/components/table-bulk-actions'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Table,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { useI18n } from '@/i18n/provider'
import { downloadCsv, generateCsv } from '@/lib/csv-export'
import { formatDateTime } from '@/lib/format'
import { useRowSelection, type RowSelection } from '@/lib/row-selection'
import { tableSearch, tableSelectionScope } from '@/lib/search-params'
import { MAIL_PAGE_SIZES, pageSize } from '@/lib/pagination'
import { TableScroll } from '@/components/table-scroll'

export const Route = createFileRoute('/_app/audit')({
  validateSearch: (search) => tableSearch(search, MAIL_PAGE_SIZES),
  component: AuditPage,
})

function AuditRowDetails({ open, onToggle }: { open: boolean; onToggle: () => void }) {
  const { t } = useI18n()
  return (
    <Button
      variant="ghost"
      size="icon-xs"
      onClick={onToggle}
      aria-expanded={open}
      aria-label={t('audit.details')}
    >
      {open ? (
        <ChevronDown className="size-4" aria-hidden />
      ) : (
        <ChevronRight className="size-4" aria-hidden />
      )}
    </Button>
  )
}

function AuditRow({ entry, selection }: { entry: AuditEntry; selection: RowSelection }) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const hasDetails = entry.details !== null && entry.details !== undefined && entry.details !== ''
  return (
    <>
      <TableRow>
        <TableSelectionCell
          selection={selection}
          id={String(entry.id)}
          label={`${entry.action} (${entry.id})`}
        />
        <TableCell className="whitespace-nowrap">{formatDateTime(entry.at)}</TableCell>
        <TableCell className="whitespace-nowrap">{entry.actor_name || entry.actor}</TableCell>
        <TableCell className="font-mono text-xs">{entry.action}</TableCell>
        <TableCell className="max-w-56 truncate">{entry.target}</TableCell>
        <TableCell>
          <Badge variant={entry.outcome === 'ok' ? 'secondary' : 'destructive'}>
            {t(entry.outcome === 'ok' ? 'audit.outcomes.ok' : 'audit.outcomes.failed')}
          </Badge>
        </TableCell>
        <TableCell className="w-10">
          {hasDetails ? <AuditRowDetails open={open} onToggle={() => setOpen((v) => !v)} /> : null}
        </TableCell>
      </TableRow>
      {open && hasDetails ? (
        <TableRow>
          <TableCell colSpan={7} className="bg-muted/40">
            {entry.error ? <p className="mb-2 text-sm text-destructive">{entry.error}</p> : null}
            <pre className="max-h-72 overflow-auto text-xs">
              {typeof entry.details === 'string'
                ? entry.details
                : JSON.stringify(entry.details, null, 2)}
            </pre>
          </TableCell>
        </TableRow>
      ) : null}
    </>
  )
}

function AuditPage() {
  const { t } = useI18n()
  const search = Route.useSearch()
  const navigate = Route.useNavigate()
  const page = search.page ?? 0
  const perPage = pageSize(search.per_page ?? 50, MAIL_PAGE_SIZES)
  const audit = useAudit({
    ...search,
    page,
    per_page: perPage,
  })

  const controls = useRemoteTable<AuditEntry>(
    'audit',
    [
      { id: 'at', header: t('audit.when'), dataType: 'date', filterLabel: formatDateTime },
      { id: 'actor', header: t('audit.actor') },
      { id: 'action', header: t('audit.action') },
      { id: 'target', header: t('audit.target') },
      {
        id: 'outcome',
        header: t('audit.outcome'),
        filterLabel: (value) => t(value === 'ok' ? 'audit.outcomes.ok' : 'audit.outcomes.failed'),
      },
    ],
    search,
    (next) => void navigate({ search: next }),
  )

  const data = currentTablePage(audit)
  const items = data?.items ?? []
  const selection = useRowSelection(tableSelectionScope(search), items, (entry) => String(entry.id))
  const selectedRows = selection.selectedRows

  const handleExportCsv = () => {
    const csvColumns = [
      { id: 'at', header: t('audit.when'), accessor: (row: AuditEntry) => formatDateTime(row.at) },
      {
        id: 'actor',
        header: t('audit.actor'),
        accessor: (row: AuditEntry) => row.actor_name || row.actor,
      },
      { id: 'action', header: t('audit.action') },
      { id: 'target', header: t('audit.target') },
      { id: 'outcome', header: t('audit.outcome') },
    ]
    const csvContent = generateCsv(selectedRows, csvColumns)
    downloadCsv(csvContent, 'audit-log')
  }

  return (
    <div className="flex h-full min-h-0 flex-col gap-4 overflow-hidden">
      <h1 className="text-lg font-semibold tracking-tight">{t('audit.title')}</h1>

      <TableToolbar controls={controls} />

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

      <TableScroll label={t('audit.title')}>
        <Table>
          <TableHeader>
            <TableRow>
              <TableSelectionHead selection={selection} empty={!items.length} />
              {controls.columns.map((column) => (
                <TableColumnHead key={column.id} column={column} controls={controls} />
              ))}
              <TableHead />
            </TableRow>
          </TableHeader>
          <RemoteTableBody query={audit} columns={7} empty={!items.length} loadingRows={8}>
            {items.map((entry) => (
              <AuditRow key={entry.id} entry={entry} selection={selection} />
            ))}
          </RemoteTableBody>
        </Table>
      </TableScroll>
      {data ? (
        <Pagination
          page={page}
          perPage={perPage}
          pageSizes={MAIL_PAGE_SIZES}
          onPerPage={(size) =>
            void navigate({ search: (prev) => ({ ...prev, page: undefined, per_page: size }) })
          }
          total={data.total}
          onPage={(next) => {
            void navigate({ search: (prev) => ({ ...prev, page: next || undefined }) })
          }}
        />
      ) : null}
    </div>
  )
}
