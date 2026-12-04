import { AlertTriangle, ArrowUpRight, ChevronDown } from 'lucide-react'

import type { MetricGroup, Overview, Report, SourceState } from '@/api/endpoints'
import { LocalDataTable } from '@/components/table/controls'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { useI18n } from '@/i18n/provider'
import { formatBytes, formatDateTime } from '@/lib/format'
import { overviewDetail, reportDetail, type MetricDetail } from '@/lib/metric-details'

/** Text for a metric value: an em dash when the source has no value, never a fabricated zero. */
function metricValue(group: MetricGroup | undefined): string {
  const value = group?.value
  return value === null || value === undefined ? '—' : value.toLocaleString()
}

function DetailButton({
  detail,
  onDetail,
  stretch = false,
}: {
  detail: MetricDetail
  onDetail?: (detail: MetricDetail) => void
  stretch?: boolean
}) {
  const { t } = useI18n()
  if (!onDetail) return t(detail.labelKey)
  return (
    <button
      type="button"
      className={`inline-flex items-center gap-1 text-left hover:text-primary focus-visible:rounded-sm focus-visible:outline-2 focus-visible:outline-ring ${stretch ? 'after:absolute after:inset-0 after:rounded-lg focus-visible:after:ring-2 focus-visible:after:ring-ring' : 'text-primary underline-offset-4 hover:underline'}`}
      onClick={() => onDetail(detail)}
    >
      {t(detail.labelKey)}
      <ArrowUpRight className="size-3.5 shrink-0" aria-hidden />
    </button>
  )
}

function MetricTile({
  labelKey,
  value,
  testId,
  onDetail,
}: {
  labelKey: string
  value: string
  testId: string
  onDetail?: (detail: MetricDetail) => void
}) {
  return (
    <Card className="relative gap-2 py-4">
      <CardHeader className="px-4">
        <CardTitle className="text-xs font-medium text-muted-foreground">
          <DetailButton
            detail={{ ...overviewDetail(testId, value), labelKey }}
            onDetail={onDetail}
            stretch
          />
        </CardTitle>
      </CardHeader>
      <CardContent className="px-4">
        <p className="text-2xl font-semibold tabular-nums" data-testid={`metric-${testId}`}>
          {value}
        </p>
      </CardContent>
    </Card>
  )
}

/**
 * Explicit warning for a non-ok metrics source; the raw server counters are not summed into a
 * zero, so group values are shown as an em dash and the reason travels here instead.
 */
function SourceWarning({ state }: { state: SourceState }) {
  const { t } = useI18n()
  if (state.state === 'ok') return null
  const body =
    state.state === 'unavailable'
      ? t('dashboard.source.unavailable', { reason: state.reason })
      : state.state === 'auth_failed'
        ? t('dashboard.source.authFailed')
        : t('dashboard.source.disabled')
  return (
    <Alert variant="destructive" data-testid="metrics-source-warning">
      <AlertTriangle className="size-4" aria-hidden />
      <AlertTitle>{t('dashboard.source.title')}</AlertTitle>
      <AlertDescription>
        <p>{body}</p>
        <p>{t('dashboard.source.hint')}</p>
      </AlertDescription>
    </Alert>
  )
}

const MAIL_FIELDS = ['delivered', 'failed', 'spam', 'blocked'] as const
const ACTIVITY_FIELDS = ['imap_appended', 'auth_success', 'auth_failed', 'jmap_calls'] as const
const CONNECTION_FIELDS = [
  'smtp_connections',
  'imap_connections',
  'delivery_connections',
  'http_connections',
  'pop3_connections',
  'sieve_connections',
] as const

function numberValue(value: number | null | undefined): string {
  return value == null ? '—' : value.toLocaleString()
}

/** Current native state and observed activity, even when SMTP counters are not emitted. */
export function MetricsSummary({
  overview,
  onDetail,
}: {
  overview: Overview
  onDetail?: (detail: MetricDetail) => void
}) {
  const { t } = useI18n()
  const queueTotal = overview.queue_total ?? null
  const mailFields = MAIL_FIELDS.filter((field) => overview[field].value != null)
  const activityFields = ACTIVITY_FIELDS.filter((field) => overview.activity[field].value != null)
  return (
    <div className="flex flex-col gap-4">
      <SourceWarning state={overview.source_state} />
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <MetricTile
          labelKey="dashboard.server.users"
          value={numberValue(overview.server.users)}
          testId="users"
          onDetail={onDetail}
        />
        <MetricTile
          labelKey="dashboard.server.domains"
          value={numberValue(overview.server.domains)}
          testId="domains"
          onDetail={onDetail}
        />
        <MetricTile
          labelKey="dashboard.tiles.queue"
          value={queueTotal === null ? '—' : queueTotal.toLocaleString()}
          testId="queue"
          onDetail={onDetail}
        />
        <MetricTile
          labelKey="dashboard.server.memory"
          value={formatBytes(overview.server.memory_bytes)}
          testId="memory"
          onDetail={onDetail}
        />
      </div>
      {queueTotal === null ? (
        <p className="text-xs text-destructive" data-testid="queue-unavailable">
          {t('dashboard.queue.failed')}
        </p>
      ) : null}
      <div className="grid gap-4 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
        <Card className="gap-4 py-4">
          <CardHeader className="px-4">
            <CardTitle className="text-sm">{t('dashboard.activity.title')}</CardTitle>
          </CardHeader>
          <CardContent className="flex flex-col gap-4 px-4">
            {activityFields.length ? (
              <dl className="grid grid-cols-2 gap-4 xl:grid-cols-4">
                {activityFields.map((field) => (
                  <div key={field} className="relative flex flex-col gap-1">
                    <dt className="text-xs text-muted-foreground">
                      <DetailButton
                        detail={overviewDetail(
                          field,
                          metricValue(overview.activity[field]),
                          overview.activity[field],
                        )}
                        onDetail={onDetail}
                        stretch
                      />
                    </dt>
                    <dd
                      className="text-xl font-semibold tabular-nums"
                      data-testid={`metric-${field}`}
                    >
                      {metricValue(overview.activity[field])}
                    </dd>
                  </div>
                ))}
              </dl>
            ) : (
              <p className="text-sm text-muted-foreground">{t('dashboard.activity.noData')}</p>
            )}
            <p className="text-xs text-muted-foreground">{t('dashboard.activity.note')}</p>
          </CardContent>
        </Card>
        <Card className="gap-4 py-4">
          <CardHeader className="px-4">
            <CardTitle className="text-sm">{t('dashboard.server.connections')}</CardTitle>
          </CardHeader>
          <CardContent className="px-4">
            <dl className="grid grid-cols-3 gap-4">
              {CONNECTION_FIELDS.map((field) => (
                <div key={field} className="relative flex flex-col gap-1">
                  <dt className="text-xs text-muted-foreground">
                    <DetailButton
                      detail={overviewDetail(field, numberValue(overview.server[field]))}
                      onDetail={onDetail}
                      stretch
                    />
                  </dt>
                  <dd className="font-medium tabular-nums" data-testid={`metric-${field}`}>
                    {numberValue(overview.server[field])}
                  </dd>
                </div>
              ))}
            </dl>
          </CardContent>
        </Card>
      </div>
      <Collapsible className="rounded-lg border" defaultOpen={mailFields.length > 0}>
        <CollapsibleTrigger className="flex w-full items-center justify-between gap-4 p-4 text-left text-sm font-medium">
          <span>{t('dashboard.mail.title')}</span>
          <ChevronDown className="size-4 shrink-0" aria-hidden />
        </CollapsibleTrigger>
        {mailFields.length === 0 ? (
          <p className="px-4 pb-4 text-sm text-muted-foreground" data-testid="metrics-unknown-hint">
            {t('dashboard.mail.noData')}
          </p>
        ) : null}
        <CollapsibleContent className="flex flex-col gap-4 px-4 pb-4">
          {mailFields.length ? (
            <dl className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-5">
              {mailFields.map((field) => (
                <div key={field} className="relative flex flex-col gap-1">
                  <dt className="text-xs text-muted-foreground">
                    <DetailButton
                      detail={overviewDetail(field, metricValue(overview[field]), overview[field])}
                      onDetail={onDetail}
                      stretch
                    />
                  </dt>
                  <dd
                    className="text-xl font-semibold tabular-nums"
                    data-testid={`metric-${field}`}
                  >
                    {metricValue(overview[field])}
                  </dd>
                </div>
              ))}
            </dl>
          ) : null}
          <p className="text-xs text-muted-foreground">{t('dashboard.eventsNote')}</p>
        </CollapsibleContent>
      </Collapsible>
      <p className="text-xs text-muted-foreground">
        {t('dashboard.updated', { at: formatDateTime(overview.polled_at) })}
      </p>
    </div>
  )
}

/** A drill-down report; an unavailable source is a typed warning, not fabricated zero rows. */
export function ReportTable({
  report,
  onDetail,
}: {
  report: Report
  onDetail?: (detail: MetricDetail) => void
}) {
  const { t } = useI18n()
  const isQueue = report.kind === 'queue'
  const queueLine = !isQueue ? null : report.queue_total === null ||
    report.queue_total === undefined ? (
    <p className="text-xs text-destructive" data-testid="queue-unavailable">
      {t('dashboard.queue.failed')}
    </p>
  ) : (
    <p className="text-sm text-muted-foreground">
      {t('dashboard.reports.queueTotal', { count: report.queue_total.toLocaleString() })}
    </p>
  )
  if (report.source_state.state !== 'ok') {
    return (
      <div className="flex flex-col gap-3">
        {queueLine}
        <SourceWarning state={report.source_state} />
      </div>
    )
  }
  return (
    <div className="flex flex-col gap-3">
      {queueLine}
      <LocalDataTable
        key={report.kind}
        data={report.categories}
        emptyMessage={t('dashboard.reports.empty')}
        rowKey={(row) => row.name}
        selectable
        exportFilename={`report-${report.kind}`}
        columns={[
          {
            id: 'name',
            header: t('dashboard.reports.category'),
            filterLabel: (value) => t('dashboard.reports.categories.' + value),
            cell: (row) => <DetailButton detail={reportDetail(report, row)} onDetail={onDetail} />,
          },
          {
            id: 'value',
            header: t('dashboard.reports.value'),
            dataType: 'number',
            className: 'text-right tabular-nums',
            cell: (row) => (
              <span data-testid={'report-' + row.name}>
                {row.value == null ? '—' : row.value.toLocaleString()}
              </span>
            ),
          },
          {
            id: 'sources',
            header: t('dashboard.reports.sources'),
            dataType: 'string-array',
            className: 'max-w-80 min-w-40 whitespace-normal [overflow-wrap:anywhere]',
            cell: (row) => row.sources.join(', '),
          },
        ]}
      />
    </div>
  )
}
