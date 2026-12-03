import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'

import { createFileRoute } from '@tanstack/react-router'
import { RefreshCw, Trash2 } from 'lucide-react'
import { toast } from 'sonner'

import type { QueueStatus, QueuedDetail } from '@/api/endpoints'
import {
  meQuery,
  useBulkQueueMutation,
  useQueue,
  useQueuedItem,
  useQueueMutations,
} from '@/api/queries'
import { currentTablePage, useRemoteTable } from '@/components/table/remote-table'
import { ErrorState, LoadingState } from '@/components/data-state'
import { Pagination } from '@/components/pagination'
import {
  RemoteTableBody,
  TableColumnHead,
  TableSelectionHead,
  TableSelectionCell,
  TableToolbar,
} from '@/components/table/controls'
import { TableBulkActions } from '@/components/table-bulk-actions'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Separator } from '@/components/ui/separator'
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from '@/components/ui/sheet'
import {
  Table,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { useI18n } from '@/i18n/provider'
import { formatBytes, formatDateTime } from '@/lib/format'
import { tableSearch, tableSelectionScope } from '@/lib/search-params'
import { useRowSelection } from '@/lib/row-selection'
import { pageSize } from '@/lib/pagination'
import { TableScroll } from '@/components/table-scroll'
import { downloadCsv, generateCsv } from '@/lib/csv-export'

const STATUS_VARIANT: Record<QueueStatus, 'secondary' | 'outline' | 'destructive'> = {
  scheduled: 'secondary',
  temporary_failure: 'outline',
  permanent_failure: 'destructive',
  mixed: 'outline',
  completed: 'secondary',
}

export const Route = createFileRoute('/_app/queue')({
  validateSearch: tableSearch,
  component: QueuePage,
})

function QueueStatusBadge({ status }: { status: QueueStatus }) {
  const { t } = useI18n()
  return <Badge variant={STATUS_VARIANT[status]}>{t(`queue.status.${status}`)}</Badge>
}

function QueuePage() {
  const { t, formatError } = useI18n()
  const search = Route.useSearch()
  const navigate = Route.useNavigate()
  const { retry, remove } = useQueueMutations()
  const [selected, setSelected] = useState<string | null>(null)
  const [deleteOpen, setDeleteOpen] = useState(false)

  const page = search.page ?? 0
  const perPage = pageSize(search.per_page)
  const queue = useQueue({ ...search, page, per_page: perPage })
  const me = useQuery(meQuery)
  const canManage = me.data?.can_manage_queue ?? false
  const bulk = useBulkQueueMutation()
  const data = currentTablePage(queue)
  const items = data?.items ?? []
  const selection = useRowSelection(tableSelectionScope(search), items, (item) => item.id)
  const targets = selection.selectedRows.map((item) => ({
    id: item.id,
    label: `${item.sender} (${item.id})`,
  }))
  const exportSelected = () =>
    downloadCsv(
      generateCsv(selection.selectedRows, [
        { id: 'id', header: t('spam.details.identifier') },
        { id: 'sender', header: t('queue.sender') },
        { id: 'recipients', header: t('queue.recipients') },
        { id: 'created_at', header: t('queue.created') },
        { id: 'size', header: t('queue.size') },
        { id: 'status', header: t('queue.statusLabel') },
      ]),
      'queue',
    )
  const controls = useRemoteTable<QueuedDetail>(
    'queue',
    [
      { id: 'sender', header: t('queue.sender') },
      { id: 'recipients', header: t('queue.recipients'), className: 'hidden md:table-cell' },
      {
        id: 'created_at',
        header: t('queue.created'),
        dataType: 'date',
        filterLabel: formatDateTime,
        className: 'hidden lg:table-cell',
      },
      {
        id: 'size',
        header: t('queue.size'),
        dataType: 'number',
        filterLabel: (value) => formatBytes(Number(value)),
      },
      {
        id: 'status',
        header: t('queue.statusLabel'),
        filterLabel: (value) => t(`queue.status.${value}`),
      },
    ],
    search,
    (next) => void navigate({ search: next }),
  )
  const detail = useQueuedItem(selected)

  const retryOne = (id: string) => {
    if (retry.isPending) return
    retry.mutate(id, {
      onSuccess: () => toast.success(t('queue.retried')),
      onError: (error) => toast.error(formatError(error)),
    })
  }

  const deleteOne = (id: string) =>
    remove.mutate(id, {
      onSuccess: () => {
        toast.success(t('queue.delete'))
        setDeleteOpen(false)
        setSelected(null)
      },
    })

  return (
    <div className="flex h-full min-h-0 flex-col gap-4 overflow-hidden">
      <h1 className="text-lg font-semibold tracking-tight">{t('queue.title')}</h1>

      <TableToolbar controls={controls} />
      <TableBulkActions
        targets={targets}
        pending={bulk.isPending}
        result={bulk.data ?? null}
        error={bulk.error}
        onClearSelection={selection.clear}
        onClearResult={bulk.reset}
        onExportCsv={exportSelected}
        exportLabel={t('common.exportCsv')}
        scopeHint={t('common.selectionScopeHint')}
        actions={
          canManage
            ? [
                {
                  id: 'retry',
                  label: t('queue.retry'),
                  icon: RefreshCw,
                  confirmTitle: (count) => t('queue.bulk.retryTitle', { count }),
                  confirmDescription: () => t('queue.bulk.retryWarning'),
                  onExecute: (batch) => bulk.mutate({ action: 'retry', targets: batch }),
                },
                {
                  id: 'delete',
                  label: t('queue.delete'),
                  icon: Trash2,
                  variant: 'destructive',
                  confirmTitle: (count) => t('queue.bulk.deleteTitle', { count }),
                  confirmDescription: () => t('queue.bulk.deleteWarning'),
                  onExecute: (batch) => bulk.mutate({ action: 'delete', targets: batch }),
                },
              ]
            : []
        }
      />

      <TableScroll label={t('queue.title')}>
        <Table>
          <TableHeader>
            <TableRow>
              <TableSelectionHead
                selection={selection}
                disabled={bulk.isPending}
                empty={!items.length}
              />
              {controls.columns.map((column) => (
                <TableColumnHead key={column.id} column={column} controls={controls} />
              ))}
              <TableHead className="text-right">{t('common.actions')}</TableHead>
            </TableRow>
          </TableHeader>
          <RemoteTableBody query={queue} columns={7} empty={!items.length}>
            {items.map((item) => (
              <TableRow key={item.id}>
                <TableSelectionCell
                  selection={selection}
                  id={item.id}
                  label={`${item.sender} (${item.id})`}
                  disabled={bulk.isPending}
                />
                <TableCell className="max-w-56 truncate font-medium">
                  <button
                    type="button"
                    className="text-primary underline-offset-4 hover:underline"
                    onClick={() => setSelected(item.id)}
                  >
                    {item.sender}
                  </button>
                </TableCell>
                <TableCell className="hidden max-w-64 md:table-cell">
                  <span className="truncate">
                    {item.recipients.join(', ')}
                    {item.recipients.length > 1 ? (
                      <span className="ml-1 text-muted-foreground">
                        ({item.recipients.length})
                      </span>
                    ) : null}
                  </span>
                </TableCell>
                <TableCell className="hidden lg:table-cell">
                  {formatDateTime(item.created_at)}
                </TableCell>
                <TableCell className="tabular-nums">{formatBytes(item.size)}</TableCell>
                <TableCell>
                  <QueueStatusBadge status={item.status} />
                </TableCell>
                <TableCell className="text-right">
                  <div className="flex justify-end gap-1">
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      aria-label={t('queue.retry')}
                      disabled={retry.isPending || bulk.isPending || !canManage}
                      onClick={() => retryOne(item.id)}
                    >
                      <RefreshCw className="size-4" aria-hidden />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      aria-label={t('queue.delete')}
                      disabled={bulk.isPending || !canManage}
                      onClick={() => {
                        setSelected(item.id)
                        setDeleteOpen(true)
                      }}
                    >
                      <Trash2 className="size-4" aria-hidden />
                    </Button>
                  </div>
                </TableCell>
              </TableRow>
            ))}
          </RemoteTableBody>
        </Table>
      </TableScroll>
      {data ? (
        <Pagination
          page={page}
          perPage={perPage}
          disabled={bulk.isPending}
          onPerPage={(size) =>
            void navigate({ search: (prev) => ({ ...prev, page: undefined, per_page: size }) })
          }
          total={data.total}
          onPage={(next) =>
            void navigate({ search: (prev) => ({ ...prev, page: next || undefined }) })
          }
        />
      ) : null}

      <Sheet
        open={selected !== null}
        onOpenChange={(open) => {
          if (!open) setSelected(null)
        }}
      >
        <SheetContent side="right" className="w-full overflow-y-auto sm:max-w-lg">
          <SheetHeader>
            <SheetTitle>{t('queue.detailTitle')}</SheetTitle>
            <SheetDescription className="break-all">{detail.data?.sender}</SheetDescription>
          </SheetHeader>
          {detail.isLoading ? (
            <LoadingState rows={4} />
          ) : detail.isError ? (
            <ErrorState error={detail.error} onRetry={() => void detail.refetch()} />
          ) : detail.data ? (
            <div className="flex flex-col gap-3 px-4 pb-4">
              <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-sm">
                <dt className="text-muted-foreground">{t('queue.recipients')}</dt>
                <dd className="break-all">{detail.data.recipients.join(', ')}</dd>
                <dt className="text-muted-foreground">{t('queue.created')}</dt>
                <dd>{formatDateTime(detail.data.created_at)}</dd>
                <dt className="text-muted-foreground">{t('queue.nextRetry')}</dt>
                <dd>{formatDateTime(detail.data.next_retry)}</dd>
                <dt className="text-muted-foreground">{t('queue.size')}</dt>
                <dd>{formatBytes(detail.data.size)}</dd>
                {detail.data.received_from_ip ? (
                  <>
                    <dt className="text-muted-foreground">{t('queue.receivedFrom')}</dt>
                    <dd>{detail.data.received_from_ip}</dd>
                  </>
                ) : null}
              </dl>
              <Separator />
              <h3 className="text-sm font-medium">{t('queue.recipientStatus')}</h3>
              <ul className="flex flex-col divide-y rounded-md border text-sm">
                {detail.data.recipients_detail.map((recipient) => (
                  <li key={recipient.address} className="flex flex-col gap-1 p-2">
                    <div className="flex items-center justify-between gap-2">
                      <span className="break-all font-medium">{recipient.address}</span>
                      <div className="flex items-center gap-1">
                        <Badge variant="outline">{recipient.status}</Badge>
                      </div>
                    </div>
                    <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-xs text-muted-foreground">
                      <span>
                        {t('queue.retries')}: {recipient.retry_count}
                      </span>
                      {recipient.response_code ? (
                        <span>
                          {t('queue.responseCode')}: {recipient.response_code}
                        </span>
                      ) : null}
                      {recipient.next_retry ? (
                        <span>
                          {t('queue.nextRetry')}: {formatDateTime(recipient.next_retry)}
                        </span>
                      ) : null}
                      {recipient.expires_at ? (
                        <span>
                          {t('queue.expires')}: {formatDateTime(recipient.expires_at)}
                        </span>
                      ) : null}
                    </div>
                    {recipient.message ? <p className="text-xs">{recipient.message}</p> : null}
                  </li>
                ))}
              </ul>
              {retry.isError ? (
                <p role="alert" className="text-sm text-destructive">
                  {formatError(retry.error)}
                </p>
              ) : null}
              <div className="flex gap-2">
                <Button
                  size="sm"
                  onClick={() => selected && retryOne(selected)}
                  disabled={retry.isPending || bulk.isPending || selected === null || !canManage}
                >
                  <RefreshCw className="size-4" aria-hidden />
                  {retry.isPending ? t('queue.retrying') : t('queue.retry')}
                </Button>
                <Button
                  variant="destructive"
                  size="sm"
                  onClick={() => setDeleteOpen(true)}
                  disabled={bulk.isPending || selected === null || !canManage}
                >
                  <Trash2 className="size-4" aria-hidden />
                  {t('queue.delete')}
                </Button>
              </div>
            </div>
          ) : null}
        </SheetContent>
      </Sheet>

      <AlertDialog
        open={deleteOpen}
        onOpenChange={(open) => {
          if (!open && !remove.isPending) setDeleteOpen(false)
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('queue.deleteTitle')}</AlertDialogTitle>
            <AlertDialogDescription>{t('queue.deleteWarning')}</AlertDialogDescription>
          </AlertDialogHeader>
          {remove.isError ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(remove.error)}
            </p>
          ) : null}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={remove.isPending}>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              disabled={remove.isPending}
              onClick={(event) => {
                event.preventDefault()
                if (!selected || remove.isPending) return
                deleteOne(selected)
              }}
            >
              {t('common.delete')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  )
}
