import { createFileRoute } from '@tanstack/react-router'
import { useRef, useState } from 'react'

import type { MetricsWindow, ReportKind } from '@/api/endpoints'
import { useMetricsOverview, useMetricsReport, useMetricsSeries } from '@/api/queries'
import { ErrorState, LoadingState } from '@/components/data-state'
import { MetricsSummary, ReportTable } from '@/components/metrics-summary'
import { MetricsTrend } from '@/components/metrics-trend'
import { MetricDetails } from '@/components/metric-details'
import { ServerBlockedIps } from '@/components/server-blocked-ips'
import { Button } from '@/components/ui/button'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { useI18n } from '@/i18n/provider'
import { strParam } from '@/lib/search-params'
import type { MetricDetail } from '@/lib/metric-details'

const TABS = ['overview', 'spam', 'blocked', 'errors', 'queue'] as const
type DashboardTab = (typeof TABS)[number]

const REPORT_KINDS = ['spam', 'blocked', 'errors', 'queue'] as const

const WINDOWS = ['24h', '7d'] as const

interface DashboardSearch {
  tab?: DashboardTab
  window?: MetricsWindow
}

function isTab(value: unknown): value is DashboardTab {
  return typeof value === 'string' && (TABS as readonly string[]).includes(value)
}

function isWindow(value: unknown): value is MetricsWindow {
  return value === '24h' || value === '7d'
}

export const Route = createFileRoute('/_app/')({
  validateSearch: (search: Record<string, unknown>): DashboardSearch => {
    const tab = strParam(search.tab)
    const window = strParam(search.window)
    return {
      tab: isTab(tab) ? tab : undefined,
      window: isWindow(window) ? window : undefined,
    }
  },
  component: DashboardPage,
})

function WindowToggle({
  value,
  onChange,
}: {
  value: MetricsWindow
  onChange: (window: MetricsWindow) => void
}) {
  const { t } = useI18n()
  return (
    <div
      role="group"
      aria-label={t('dashboard.window.label')}
      className="flex items-center gap-0.5 rounded-lg bg-muted p-0.5"
    >
      {WINDOWS.map((option) => (
        <Button
          key={option}
          type="button"
          size="sm"
          variant={value === option ? 'secondary' : 'ghost'}
          aria-pressed={value === option}
          onClick={() => onChange(option)}
        >
          {t(`dashboard.window.${option}`)}
        </Button>
      ))}
    </div>
  )
}

function OverviewTab({
  window,
  onDetail,
}: {
  window: MetricsWindow
  onDetail: (detail: MetricDetail) => void
}) {
  const overview = useMetricsOverview()
  const series = useMetricsSeries(window)

  if (overview.isError) {
    return <ErrorState error={overview.error} onRetry={() => void overview.refetch()} />
  }
  if (overview.isLoading || !overview.data) {
    return <LoadingState rows={4} />
  }
  return (
    <div className="flex flex-col gap-4">
      <MetricsSummary overview={overview.data} onDetail={onDetail} />
      {series.isError ? (
        <ErrorState error={series.error} onRetry={() => void series.refetch()} />
      ) : series.isLoading || !series.data ? (
        <LoadingState rows={3} />
      ) : (
        <MetricsTrend series={series.data} />
      )}
    </div>
  )
}

function ReportTab({
  kind,
  onDetail,
}: {
  kind: ReportKind
  onDetail: (detail: MetricDetail) => void
}) {
  const report = useMetricsReport(kind)
  if (report.isError) {
    return <ErrorState error={report.error} onRetry={() => void report.refetch()} />
  }
  if (report.isLoading || !report.data) {
    return <LoadingState rows={5} />
  }
  return <ReportTable report={report.data} onDetail={onDetail} />
}

function DashboardPage() {
  const { t } = useI18n()
  const search = Route.useSearch()
  const navigate = Route.useNavigate()
  const { me } = Route.useRouteContext()
  const [detail, setDetail] = useState<MetricDetail | null>(null)
  const opener = useRef<HTMLElement | null>(null)
  const openDetail = (next: MetricDetail) => {
    opener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null
    setDetail(next)
  }
  const tab = search.tab ?? 'overview'
  const window = search.window ?? '24h'

  return (
    <div className="flex w-full min-w-0 max-w-7xl flex-col gap-4">
      <h1 className="text-lg font-semibold tracking-tight">{t('dashboard.title')}</h1>
      <Tabs
        value={tab}
        onValueChange={(value) =>
          void navigate({
            search: (prev) => ({
              ...prev,
              tab: value === 'overview' ? undefined : (value as DashboardTab),
            }),
          })
        }
      >
        <div className="flex min-w-0 flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
          <div className="min-w-0 overflow-x-auto overflow-y-hidden">
            <TabsList>
              {TABS.map((value) => (
                <TabsTrigger key={value} value={value}>
                  {t(`dashboard.tabs.${value}`)}
                </TabsTrigger>
              ))}
            </TabsList>
          </div>
          {tab === 'overview' ? (
            <WindowToggle
              value={window}
              onChange={(next) =>
                void navigate({
                  search: (prev) => ({ ...prev, window: next === '24h' ? undefined : next }),
                })
              }
            />
          ) : null}
        </div>
        <TabsContent value="overview">
          <OverviewTab window={window} onDetail={openDetail} />
        </TabsContent>
        {REPORT_KINDS.map((kind) => (
          <TabsContent key={kind} value={kind}>
            <div className="flex min-w-0 flex-col gap-4">
              {kind === 'blocked' && me.can_view_server ? (
                <ServerBlockedIps canUnblock={me.can_manage_server && me.can_run_server_actions} />
              ) : null}
              {kind === 'blocked' ? (
                <h2 className="text-base font-semibold">{t('dashboard.details.blockEvents')}</h2>
              ) : null}
              <ReportTab kind={kind} onDetail={openDetail} />
            </div>
          </TabsContent>
        ))}
      </Tabs>
      <MetricDetails
        detail={detail}
        me={me}
        window={window}
        onClose={() => setDetail(null)}
        restoreFocus={() => opener.current?.focus()}
      />
    </div>
  )
}
