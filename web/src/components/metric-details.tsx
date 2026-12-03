import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { ArrowUpRight } from 'lucide-react'

import { domains, type Me, type MetricsWindow } from '@/api/endpoints'
import { useMetricsSeries } from '@/api/queries'
import { ErrorState, LoadingState } from '@/components/data-state'
import { MetricsTrend, type MetricsHistoryMode } from '@/components/metrics-trend'
import { RelatedServerLogs } from '@/components/server-logs'
import { DEFAULT_SPAM_TAB } from '@/components/spam-tabs'
import { LocalDataTable } from '@/components/table/controls'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { useI18n } from '@/i18n/provider'
import type { MetricDetail } from '@/lib/metric-details'

const detailLinkClass =
  'inline-flex items-center gap-1 text-sm text-primary underline-offset-4 hover:underline'

function DomainDetails() {
  const { t } = useI18n()
  const query = useQuery({ queryKey: ['domains'], queryFn: domains, retry: false })
  if (query.isError) return <ErrorState error={query.error} onRetry={() => void query.refetch()} />
  if (!query.data) return <LoadingState />
  return (
    <LocalDataTable
      data={query.data}
      rowKey={(domain) => domain.id}
      columns={[
        {
          id: 'name',
          header: t('dashboard.server.domains'),
          cell: (domain) => (
            <Link
              to="/mailboxes"
              search={{ filters: JSON.stringify({ domain: [domain.name] }) }}
              className="text-primary underline-offset-4 hover:underline"
            >
              {domain.name}
            </Link>
          ),
        },
      ]}
    />
  )
}

function HistoryDetails({ window, metric }: { window: MetricsWindow; metric: MetricsHistoryMode }) {
  const series = useMetricsSeries(window)
  if (series.isError)
    return <ErrorState error={series.error} onRetry={() => void series.refetch()} />
  if (!series.data) return <LoadingState />
  return <MetricsTrend series={series.data} metric={metric} />
}

export function MetricDetails({
  detail,
  me,
  window,
  onClose,
  restoreFocus,
}: {
  detail: MetricDetail | null
  me: Me
  window: MetricsWindow
  onClose: () => void
  restoreFocus: () => void
}) {
  const { t } = useI18n()
  const wide = detail?.history !== undefined || detail?.kind === 'domains'
  const links = detail
    ? {
        accounts: detail.kind === 'accounts',
        queue:
          (detail.kind === 'queue' ||
            detail.events?.some((event) => event === 'queue' || event === 'delivery')) &&
          me.can_view_queue,
        spam: detail.report === 'spam' && me.can_view_spam,
        server: me.can_view_server && (detail.kind === 'connections' || detail.kind === 'memory'),
        blocks: detail.kind === 'blocks' && me.can_view_server,
        eventLog: Boolean(detail.events?.length && me.can_view_server),
      }
    : null
  const hasLinks = links !== null && Object.values(links).some(Boolean)
  return (
    <Dialog
      open={detail !== null}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <DialogContent
        className={`max-h-[90dvh] min-w-0 overflow-y-auto ${wide ? 'sm:max-w-4xl' : 'sm:max-w-2xl'}`}
        showCloseButton={false}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          restoreFocus()
        }}
      >
        <DialogHeader>
          <DialogTitle>{detail ? t(detail.labelKey) : t('dashboard.details.title')}</DialogTitle>
          <DialogDescription>
            {detail ? t('dashboard.details.' + detail.kind) : ''}
          </DialogDescription>
        </DialogHeader>
        {detail ? (
          <div className="flex min-w-0 flex-col gap-5">
            <p className="flex flex-wrap items-baseline gap-2">
              <span className="text-sm text-muted-foreground">
                {t('dashboard.details.snapshot')}
              </span>
              <span className="text-2xl font-semibold tabular-nums">{detail.value}</span>
            </p>
            {detail.events?.length && me.can_view_server ? (
              <RelatedServerLogs events={detail.events} />
            ) : null}
            {detail.kind === 'domains' ? <DomainDetails /> : null}
            {detail.history ? <HistoryDetails window={window} metric={detail.history} /> : null}
            {(detail.kind === 'blocks' || detail.events?.length) && !me.can_view_server ? (
              <p className="text-sm text-muted-foreground">{t('dashboard.details.adminOnly')}</p>
            ) : null}
            {detail.sources?.length ? (
              <details className="min-w-0 text-sm text-muted-foreground">
                <summary className="cursor-pointer">{t('dashboard.reports.sources')}</summary>
                <ul className="flex flex-col gap-1 break-all">
                  {detail.sources.map((source) => (
                    <li key={source}>
                      <code>{source}</code>
                    </li>
                  ))}
                </ul>
              </details>
            ) : null}
            {hasLinks ? (
              <div className="flex flex-wrap items-center gap-x-5 gap-y-2 border-t pt-3">
                {links?.accounts ? (
                  <Link to="/mailboxes" className={detailLinkClass}>
                    {t('dashboard.details.openAccounts')}
                    <ArrowUpRight className="size-3.5 shrink-0" aria-hidden />
                  </Link>
                ) : null}
                {links?.queue ? (
                  <Link to="/queue" className={detailLinkClass}>
                    {t('dashboard.details.openQueue')}
                    <ArrowUpRight className="size-3.5 shrink-0" aria-hidden />
                  </Link>
                ) : null}
                {links?.spam ? (
                  <Link to="/spam" search={{ tab: DEFAULT_SPAM_TAB }} className={detailLinkClass}>
                    {t('dashboard.details.openSpam')}
                    <ArrowUpRight className="size-3.5 shrink-0" aria-hidden />
                  </Link>
                ) : null}
                {links?.server ? (
                  <Link
                    to="/server"
                    search={{ tab: detail.kind === 'connections' ? 'connections' : 'settings' }}
                    className={detailLinkClass}
                  >
                    {t('dashboard.details.openServer')}
                    <ArrowUpRight className="size-3.5 shrink-0" aria-hidden />
                  </Link>
                ) : null}
                {links?.blocks ? (
                  <Link to="/server" search={{ tab: 'blocked-ips' }} className={detailLinkClass}>
                    {t('server.tabs.blocked-ips')}
                    <ArrowUpRight className="size-3.5 shrink-0" aria-hidden />
                  </Link>
                ) : null}
                {links?.eventLog ? (
                  <Link to="/server" search={{ tab: 'logs' }} className={detailLinkClass}>
                    {t('dashboard.details.openEventLog')}
                    <ArrowUpRight className="size-3.5 shrink-0" aria-hidden />
                  </Link>
                ) : null}
              </div>
            ) : null}
          </div>
        ) : null}
        <DialogClose asChild>
          <Button variant="ghost" size="sm" className="justify-self-end">
            {t('common.close')}
          </Button>
        </DialogClose>
      </DialogContent>
    </Dialog>
  )
}
