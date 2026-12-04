import { useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { createFileRoute, redirect } from '@tanstack/react-router'

import { isApiError } from '@/api/client'
import {
  deleteIncomingReport,
  rescheduleReport,
  rescheduleTask,
  tasks as tasksQuery,
  tasksIndex as tasksIndexQuery,
  tasksReports as tasksReportsQuery,
  type MailReportSource,
  type MailReportView,
  type TaskView,
} from '@/api/endpoints'
import { ErrorState, LoadingState } from '@/components/data-state'
import { LocalDataTable } from '@/components/table/controls'
import type { ColumnDef } from '@/components/table/types'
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
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { useI18n } from '@/i18n/provider'
import { formatDateTime } from '@/lib/format'

const REPORT_SOURCES = ['all', 'dmarc', 'tls', 'arf'] as const satisfies readonly MailReportSource[]
const ARF_COLUMNS = ['kind', 'stored_at', 'due_at']

export const Route = createFileRoute('/_app/tasks')({
  beforeLoad: ({ context }) => {
    if (!context.me.can_view_server) throw redirect({ to: '/' })
  },
  validateSearch: (search: Record<string, unknown>) => ({
    source: REPORT_SOURCES.find((source) => source === search.source && source !== 'all'),
  }),
  component: TasksPage,
})

function optionalDate(value: string | null | undefined): string {
  return value ? formatDateTime(value) : '—'
}

function sessionCounts(row: MailReportView): string {
  const { successful_sessions: successful, failed_sessions: failed } = row
  if (successful == null && failed == null) return ''
  return `${successful ?? '—'} / ${failed ?? '—'}`
}

const RESCHEDULE_KIND = 'StoreMaintenance'
const FRESH_READ_CODES = new Set([
  'tasks.stale',
  'tasks.reschedule_unconfirmed',
  'tasks.reschedule_unknown',
  'stalwart.unavailable',
])
const DELETE_FRESH_READ_CODES = new Set([
  'tasks.stale',
  'tasks.reports.delete_unconfirmed',
  'tasks.reports.delete_unknown',
  'tasks.reports.delete_not_attributed',
])

function canReschedule(task: TaskView): boolean {
  return (
    task.kind === RESCHEDULE_KIND &&
    (task.state === 'pending' || task.state === 'retry' || task.state === 'stalled')
  )
}

type ScheduledReport = MailReportView & { due_at: string }
type ScheduleTarget = { type: 'task'; row: TaskView } | { type: 'report'; row: ScheduledReport }
type ScheduleSection = ScheduleTarget['type']

function canRescheduleReport(row: MailReportView): row is ScheduledReport {
  return (
    row.direction === 'outgoing' && (row.kind === 'dmarc' || row.kind === 'tls') && !!row.due_at
  )
}

type IncomingReport = MailReportView & { kind: 'dmarc' | 'tls'; stored_at: string }
type DeleteFailure = { kind: IncomingReport['kind']; error: unknown; refresh: boolean }

function canDeleteReport(row: MailReportView): row is IncomingReport {
  return (
    row.direction === 'received' && (row.kind === 'dmarc' || row.kind === 'tls') && !!row.stored_at
  )
}

function pad(value: number): string {
  return String(value).padStart(2, '0')
}

function nowMs(): number {
  return Date.now()
}

function toLocalInput(date: Date): string {
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`
}

function suggestedDue(value: string | null | undefined): string {
  const due = value ? new Date(value) : null
  return toLocalInput(due && due.getTime() > Date.now() ? due : new Date(Date.now() + 3_600_000))
}

function TasksPage() {
  const { t, formatError } = useI18n()
  const { me } = Route.useRouteContext()
  const client = useQueryClient()
  const tasks = useQuery({ queryKey: ['tasks'], queryFn: tasksQuery, retry: false })
  const index = useQuery({ queryKey: ['tasks', 'index'], queryFn: tasksIndexQuery, retry: false })
  const { source: reportSource = 'all' } = Route.useSearch()
  const navigate = Route.useNavigate()
  const reportRead = {
    queryKey: ['tasks', 'reports', reportSource] as const,
    queryFn: () => tasksReportsQuery(reportSource),
    retry: false as const,
  }
  const reports = useQuery(reportRead)
  const reportInventory = reports.isSuccess ? reports.data : null
  const reportSources = reportInventory?.sources ?? []
  const unavailableSources = reportSources.filter((source) => source.state === 'unavailable')
  const allSelectedEmpty =
    reportSources.length > 0 && reportSources.every((source) => source.state === 'empty')
  const summariesUnavailable =
    reportInventory?.items.some((item) => item.kind !== 'arf' && !item.summary_available) ?? false
  const emptyMessage =
    reportSource === 'all'
      ? t('tasks.reports.empty')
      : t('tasks.reports.emptyFor', {
          source: t('tasks.reports.sources.' + reportSource),
        })
  const [selected, setSelected] = useState<ScheduleTarget | null>(null)
  const [deleteTarget, setDeleteTarget] = useState<IncomingReport | null>(null)
  const [dueInput, setDueInput] = useState('')
  const [openedAt, setOpenedAt] = useState(0)
  const [failure, setFailure] = useState<{
    section: ScheduleSection
    error: unknown
    refresh: boolean
  } | null>(null)
  const [deleteFailure, setDeleteFailure] = useState<DeleteFailure | null>(null)
  const requestPending = useRef(false)
  const reportReloadPending = useRef(false)
  const rescheduleTrigger = useRef<HTMLButtonElement>(null)
  const deleteTrigger = useRef<HTMLButtonElement>(null)
  const tasksHeading = useRef<HTMLHeadingElement>(null)
  const reportsHeading = useRef<HTMLHeadingElement>(null)
  const originSection = useRef<ScheduleSection>('task')
  const reloadSchedule = async (section: ScheduleSection, deletion = deleteFailure) => {
    if (section === 'task') {
      if ((await tasks.refetch()).isSuccess) {
        setFailure((current) => (current?.section === 'task' ? null : current))
      }
      return
    }
    if (reportReloadPending.current) return
    reportReloadPending.current = true
    try {
      await client.cancelQueries({ queryKey: reportRead.queryKey, exact: true })
      const observed: { signal?: AbortSignal } = {}
      const inventory = await client.fetchQuery({
        ...reportRead,
        staleTime: 0,
        queryFn: async ({ signal }) => {
          const value = await reportRead.queryFn()
          signal.throwIfAborted()
          observed.signal = signal
          return value
        },
      })
      // TanStack may return cached data when it cancels a read and reverts the query.
      if (!observed.signal || observed.signal.aborted) return
      setFailure((current) => (current?.section === 'report' ? null : current))
      setDeleteFailure((current) => {
        if (current !== deletion) return current
        if (!current?.refresh) return null
        return inventory.sources.some(
          (source) =>
            source.kind === current.kind &&
            source.direction === 'received' &&
            source.state !== 'unavailable',
        )
          ? { ...current, refresh: false }
          : current
      })
    } catch {
      // The query displays the read error. A failed fetch cannot unlock a write.
    } finally {
      reportReloadPending.current = false
    }
  }
  const reschedule = useMutation({
    mutationFn: async ({ target, due }: { target: ScheduleTarget; due: string }) => {
      if (target.type === 'report') await rescheduleReport(target.row, due)
      else await rescheduleTask(target.row.id, target.row, due)
    },
    onSuccess: async (_, { target }) => {
      setFailure(null)
      setSelected(null)
      await Promise.all([
        client.invalidateQueries({ queryKey: ['tasks'], exact: true }),
        target.type === 'report' && client.invalidateQueries({ queryKey: ['tasks', 'reports'] }),
      ])
    },
    onError: (error, { target }) => {
      const refresh = isApiError(error) && FRESH_READ_CODES.has(error.code)
      setFailure({ section: target.type, error, refresh })
      if (refresh) {
        setSelected(null)
        if (target.type === 'report') {
          void client.invalidateQueries({ queryKey: ['tasks', 'reports'], refetchType: 'none' })
        }
        void reloadSchedule(target.type)
      }
    },
    onSettled: () => {
      requestPending.current = false
    },
  })
  const deleteReport = useMutation({
    mutationFn: (report: IncomingReport) => deleteIncomingReport(report),
    onSuccess: async () => {
      setDeleteFailure(null)
      setDeleteTarget(null)
      await client.invalidateQueries({ queryKey: ['tasks', 'reports'] })
    },
    onError: (error, target) => {
      const refresh =
        !isApiError(error) ||
        error.status === 0 ||
        error.status === 408 ||
        error.status >= 500 ||
        DELETE_FRESH_READ_CODES.has(error.code)
      const outcome = { kind: target.kind, error, refresh }
      setDeleteFailure(outcome)
      if (refresh) {
        setDeleteTarget(null)
        void client.invalidateQueries({ queryKey: ['tasks', 'reports'], refetchType: 'none' })
        void reloadSchedule('report', outcome)
      }
    },
    onSettled: () => {
      requestPending.current = false
    },
  })
  const dueAt = new Date(dueInput)
  const dueValid =
    dueInput.length > 0 && !Number.isNaN(dueAt.getTime()) && dueAt.getTime() > openedAt
  const actionLocked =
    reschedule.isPending || deleteReport.isPending || !!failure?.refresh || !!deleteFailure?.refresh
  const openReschedule = (target: ScheduleTarget, button: HTMLButtonElement) => {
    rescheduleTrigger.current = button
    originSection.current = target.type
    setFailure(null)
    setOpenedAt(nowMs())
    setDueInput(suggestedDue(target.row.due_at))
    setSelected(target)
  }
  const submit = () => {
    if (!selected || !dueValid || requestPending.current) return
    requestPending.current = true
    reschedule.mutate({ target: selected, due: dueAt.toISOString() })
  }
  const hasReschedulableTasks = me.can_manage_server && tasks.data?.items.some(canReschedule)
  const hasReportActions =
    me.can_manage_server &&
    ((reportInventory?.items.some(canRescheduleReport) ?? false) ||
      (reportInventory?.items.some(canDeleteReport) ?? false))
  const scheduleAction = (target: ScheduleTarget) => (
    <Button
      variant="ghost"
      size="sm"
      disabled={actionLocked}
      onClick={(event) => openReschedule(target, event.currentTarget)}
    >
      {t(target.type === 'task' ? 'tasks.tasks.reschedule' : 'tasks.reports.reschedule')}
    </Button>
  )
  const deleteAction = (report: IncomingReport) => (
    <Button
      variant="ghost"
      size="sm"
      disabled={actionLocked}
      onClick={(event) => {
        deleteTrigger.current = event.currentTarget
        setDeleteFailure(null)
        setDeleteTarget(report)
      }}
    >
      {t('tasks.reports.delete')}
    </Button>
  )
  const scheduleFeedback = (section: ScheduleSection) =>
    failure?.section === section && !selected ? (
      <div role="alert" className="space-y-1 text-sm text-destructive">
        <p>{formatError(failure.error)}</p>
        {failure.refresh ? (
          <p>
            {t(
              section === 'task' ? 'tasks.tasks.refreshRequired' : 'tasks.reports.refreshRequired',
            )}
          </p>
        ) : null}
      </div>
    ) : null
  const scheduleType = selected?.type === 'report' ? 'reports' : 'tasks'
  const selectedKind =
    selected?.type === 'report'
      ? t('tasks.reports.kinds.' + selected.row.kind)
      : (selected?.row.kind ?? '')

  return (
    <div className="flex min-w-0 flex-col gap-6">
      <div className="flex flex-col gap-1">
        <h1 className="text-lg font-semibold tracking-tight">{t('tasks.title')}</h1>
        <p className="text-sm text-muted-foreground">{t('tasks.subtitle')}</p>
      </div>

      <section className="flex min-w-0 flex-col gap-3">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="flex min-w-0 flex-col gap-1">
            <h2 ref={tasksHeading} tabIndex={-1} className="text-base font-semibold">
              {t('tasks.tasks.title')}
            </h2>
            <p className="text-sm text-muted-foreground">{t('tasks.tasks.hint')}</p>
            {tasks.data ? (
              <p className="text-xs text-muted-foreground">
                {t('tasks.tasks.total', { count: tasks.data.total })}
              </p>
            ) : null}
          </div>
          <Button
            variant="outline"
            disabled={tasks.isFetching || reschedule.isPending}
            onClick={() => void reloadSchedule('task')}
          >
            {t('common.refresh')}
          </Button>
        </div>
        {scheduleFeedback('task')}
        {tasks.isPending ? <LoadingState /> : null}
        {tasks.isError ? (
          <ErrorState error={tasks.error} onRetry={() => void reloadSchedule('task')} />
        ) : null}
        {tasks.data ? (
          <LocalDataTable
            data={tasks.data.items}
            rowKey={(row) => row.id}
            emptyMessage={t('tasks.tasks.empty')}
            exportFilename="tasks"
            renderActions={
              hasReschedulableTasks
                ? (task) =>
                    canReschedule(task) ? scheduleAction({ type: 'task', row: task }) : null
                : undefined
            }
            columns={[
              { id: 'kind', header: t('tasks.tasks.kind') },
              {
                id: 'state',
                header: t('tasks.tasks.state'),
                filterLabel: (value) => t('tasks.tasks.states.' + value),
                cell: (row) => (
                  <Badge variant={taskStateVariant(row.state)}>
                    {t('tasks.tasks.states.' + row.state)}
                  </Badge>
                ),
              },
              {
                id: 'created_at',
                header: t('tasks.tasks.created'),
                dataType: 'date',
                cell: (row) => optionalDate(row.created_at),
              },
              {
                id: 'due_at',
                header: t('tasks.tasks.due'),
                dataType: 'date',
                cell: (row) => optionalDate(row.due_at),
              },
              {
                id: 'attempt',
                header: t('tasks.tasks.attempt'),
                dataType: 'number',
                cell: (row) => row.attempt ?? '—',
              },
              {
                id: 'failed_at',
                header: t('tasks.tasks.failed'),
                dataType: 'date',
                cell: (row) => optionalDate(row.failed_at),
              },
              {
                id: 'window_end',
                header: t('tasks.tasks.windowEnd'),
                dataType: 'date',
                cell: (row) => optionalDate(row.window_end),
              },
            ]}
          />
        ) : null}
      </section>

      <section className="flex min-w-0 flex-col gap-3">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="flex min-w-0 flex-col gap-1">
            <h2 className="text-base font-semibold">{t('tasks.index.title')}</h2>
            <p className="text-sm text-muted-foreground">{t('tasks.index.hint')}</p>
          </div>
          <Button
            variant="outline"
            disabled={index.isFetching}
            onClick={() => void index.refetch()}
          >
            {t('common.refresh')}
          </Button>
        </div>
        {index.isPending ? <LoadingState /> : null}
        {index.isError ? (
          <>
            <ErrorState error={index.error} onRetry={() => void index.refetch()} />
            <p className="text-xs text-muted-foreground">{t('tasks.index.permissionHint')}</p>
          </>
        ) : null}
        {index.data ? (
          <LocalDataTable
            data={index.data.items}
            rowKey={(row) => row.id}
            emptyMessage={t('tasks.index.empty')}
            exportFilename="index-queues"
            columns={[
              { id: 'index', header: t('tasks.index.index') },
              {
                id: 'partition',
                header: t('tasks.index.partition'),
                dataType: 'number',
              },
              {
                id: 'queued_updates',
                header: t('tasks.index.updates'),
                dataType: 'number',
              },
              {
                id: 'queued_deletions',
                header: t('tasks.index.deletions'),
                dataType: 'number',
              },
              {
                id: 'state',
                header: t('tasks.index.state'),
                filterLabel: (value) => t('tasks.index.states.' + value),
                cell: (row) => (
                  <Badge variant={indexStateVariant(row.state)}>
                    {t('tasks.index.states.' + row.state)}
                  </Badge>
                ),
              },
              {
                id: 'retry_at',
                header: t('tasks.index.retryAt'),
                dataType: 'date',
                cell: (row) => optionalDate(row.retry_at),
              },
            ]}
          />
        ) : null}
      </section>

      <section className="flex min-w-0 flex-col gap-3">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="flex min-w-0 flex-col gap-1">
            <h2 ref={reportsHeading} tabIndex={-1} className="text-base font-semibold">
              {t('tasks.reports.title')}
            </h2>
            <p className="text-sm text-muted-foreground">{t('tasks.reports.hint')}</p>
            {reportInventory?.total != null ? (
              <p className="text-xs text-muted-foreground">
                {t('tasks.reports.total', { count: reportInventory.total })}
              </p>
            ) : null}
            {unavailableSources.map((source) => (
              <p
                key={`${source.kind}-${source.direction}`}
                role="alert"
                className="text-xs text-destructive"
              >
                {t('tasks.reports.sourceUnavailable', {
                  source: t('tasks.reports.kinds.' + source.kind),
                })}
              </p>
            ))}
            {reportSources.map((source) =>
              source.bounded && source.total != null ? (
                <p
                  key={`${source.kind}-${source.direction}`}
                  className="text-xs text-muted-foreground"
                >
                  {t('tasks.reports.bounded', {
                    shown: source.returned,
                    total: source.total,
                    source: t('tasks.reports.kinds.' + source.kind),
                    direction: t('tasks.reports.directions.' + source.direction),
                  })}
                </p>
              ) : null,
            )}
            {summariesUnavailable ? (
              <p className="text-xs text-muted-foreground">
                {t('tasks.reports.summaryUnavailable')}
              </p>
            ) : null}
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Label htmlFor="report-source" className="text-xs font-normal text-muted-foreground">
              {t('tasks.reports.source')}
            </Label>
            <Select
              value={reportSource}
              onValueChange={(value) =>
                void navigate({
                  search: {
                    source: REPORT_SOURCES.find((source) => source === value && source !== 'all'),
                  },
                })
              }
            >
              <SelectTrigger id="report-source" size="sm" className="w-40">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {REPORT_SOURCES.map((source) => (
                  <SelectItem key={source} value={source}>
                    {t('tasks.reports.sources.' + source)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              variant="outline"
              disabled={reports.isFetching || reschedule.isPending}
              onClick={() => void reloadSchedule('report')}
            >
              {t('common.refresh')}
            </Button>
          </div>
        </div>
        {scheduleFeedback('report')}
        {deleteFailure && !deleteTarget ? (
          <div role="alert" className="space-y-1 text-sm text-destructive">
            <p>{formatError(deleteFailure.error)}</p>
            {deleteFailure.refresh ? <p>{t('tasks.reports.deleteRefreshRequired')}</p> : null}
          </div>
        ) : null}
        {reports.isPending ? <LoadingState /> : null}
        {reports.isError ? (
          <ErrorState
            error={reports.error}
            onRetry={() => void reloadSchedule('report')}
            retrying={reports.isFetching}
          />
        ) : null}
        {reportInventory && (reportInventory.items.length > 0 || allSelectedEmpty) ? (
          <LocalDataTable
            data={reportInventory.items}
            rowKey={(row) => `${row.kind}:${row.direction}:${row.id}`}
            emptyMessage={emptyMessage}
            exportFilename="mail-reports"
            renderActions={
              hasReportActions
                ? (report) =>
                    canRescheduleReport(report)
                      ? scheduleAction({ type: 'report', row: report })
                      : canDeleteReport(report)
                        ? deleteAction(report)
                        : null
                : undefined
            }
            columns={(
              [
                {
                  id: 'kind',
                  header: t('tasks.reports.kind'),
                  filterLabel: (value) => t('tasks.reports.kinds.' + value),
                  cell: (row) => (
                    <Badge variant={row.kind === 'dmarc' ? 'secondary' : 'outline'}>
                      {t('tasks.reports.kinds.' + row.kind)}
                    </Badge>
                  ),
                },
                {
                  id: 'direction',
                  header: t('tasks.reports.direction'),
                  filterLabel: (value) => t('tasks.reports.directions.' + value),
                  cell: (row) => t('tasks.reports.directions.' + row.direction),
                },
                {
                  id: 'domain',
                  header: t('tasks.reports.domain'),
                  accessor: (row) =>
                    row.domain ?? (row.domains.length ? row.domains.join(', ') : ''),
                  cell: (row) => row.domain ?? (row.domains.length ? row.domains.join(', ') : '—'),
                },
                {
                  id: 'organization',
                  header: t('tasks.reports.organization'),
                  cell: (row) => row.organization ?? '—',
                },
                {
                  id: 'period',
                  header: t('tasks.reports.period'),
                  accessor: (row) =>
                    row.period_start || row.period_end
                      ? `${row.period_start ?? ''}/${row.period_end ?? ''}`
                      : '',
                  cell: (row) =>
                    row.period_start || row.period_end
                      ? `${optionalDate(row.period_start)} – ${optionalDate(row.period_end)}`
                      : '—',
                },
                {
                  id: 'stored_at',
                  header: t(
                    reportSource === 'arf' ? 'tasks.reports.receivedAt' : 'tasks.reports.stored',
                  ),
                  dataType: 'date',
                  cell: (row) => optionalDate(row.stored_at),
                },
                {
                  id: 'due_at',
                  header: t(
                    reportSource === 'arf' ? 'tasks.reports.expiresAt' : 'tasks.reports.due',
                  ),
                  dataType: 'date',
                  cell: (row) => optionalDate(row.due_at),
                },
                {
                  id: 'record_count',
                  header: t('tasks.reports.records'),
                  dataType: 'number',
                  cell: (row) => row.record_count ?? '—',
                },
                {
                  id: 'policy_count',
                  header: t('tasks.reports.policies'),
                  dataType: 'number',
                  cell: (row) => row.policy_count ?? '—',
                },
                {
                  id: 'sessions',
                  header: t('tasks.reports.sessions'),
                  accessor: sessionCounts,
                  cell: (row) => sessionCounts(row) || '—',
                },
              ] satisfies ColumnDef<MailReportView>[]
            ).filter((column) => reportSource !== 'arf' || ARF_COLUMNS.includes(column.id))}
          />
        ) : null}
      </section>

      <AlertDialog
        open={selected !== null}
        onOpenChange={(open) => {
          if (!open && !reschedule.isPending) setSelected(null)
        }}
      >
        <AlertDialogContent
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            const button = rescheduleTrigger.current
            if (button?.isConnected && !button.disabled) button.focus()
            else
              (originSection.current === 'report' ? reportsHeading : tasksHeading).current?.focus()
          }}
        >
          <AlertDialogHeader>
            <AlertDialogTitle>
              {selected ? t(`tasks.${scheduleType}.rescheduleTitle`, { kind: selectedKind }) : ''}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {selected
                ? t(`tasks.${scheduleType}.rescheduleHint`, {
                    kind: selectedKind,
                    id: selected.row.id,
                  })
                : null}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <div className="flex flex-col gap-2">
            <Label htmlFor="task-reschedule-at">{t('tasks.tasks.dueAt')}</Label>
            <Input
              id="task-reschedule-at"
              type="datetime-local"
              value={dueInput}
              disabled={reschedule.isPending}
              onChange={(event) => setDueInput(event.target.value)}
            />
            {!dueValid && dueInput.length > 0 ? (
              <p className="text-xs text-destructive">{t('tasks.tasks.invalidDue')}</p>
            ) : null}
          </div>
          {failure && selected ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(failure.error)}
            </p>
          ) : null}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={reschedule.isPending}>
              {t('common.cancel')}
            </AlertDialogCancel>
            <AlertDialogAction
              disabled={!dueValid || reschedule.isPending}
              onClick={(event) => {
                event.preventDefault()
                submit()
              }}
            >
              {reschedule.isPending ? t('common.saving') : t(`tasks.${scheduleType}.reschedule`)}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open && !deleteReport.isPending) setDeleteTarget(null)
        }}
      >
        <AlertDialogContent
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            const button = deleteTrigger.current
            if (button?.isConnected && !button.disabled) button.focus()
            else reportsHeading.current?.focus()
          }}
        >
          <AlertDialogHeader>
            <AlertDialogTitle>
              {deleteTarget
                ? t('tasks.reports.deleteTitle', {
                    kind: t('tasks.reports.kinds.' + deleteTarget.kind),
                  })
                : ''}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {deleteTarget
                ? t('tasks.reports.deleteHint', {
                    kind: t('tasks.reports.kinds.' + deleteTarget.kind),
                    id: deleteTarget.id,
                    receivedAt: optionalDate(deleteTarget.stored_at),
                  })
                : null}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {deleteFailure && deleteTarget ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(deleteFailure.error)}
            </p>
          ) : null}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={deleteReport.isPending}>
              {t('common.cancel')}
            </AlertDialogCancel>
            <AlertDialogAction
              disabled={actionLocked}
              onClick={(event) => {
                event.preventDefault()
                if (!deleteTarget || actionLocked || requestPending.current) return
                requestPending.current = true
                deleteReport.mutate(deleteTarget)
              }}
            >
              {deleteReport.isPending ? t('common.deleting') : t('common.delete')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  )
}

function taskStateVariant(state: string): 'secondary' | 'outline' | 'destructive' {
  if (state === 'failed') return 'destructive'
  if (state === 'retry' || state === 'stalled') return 'outline'
  return 'secondary'
}

function indexStateVariant(state: string): 'secondary' | 'outline' | 'destructive' {
  if (state === 'failed') return 'destructive'
  if (state === 'unknown') return 'outline'
  return 'secondary'
}
