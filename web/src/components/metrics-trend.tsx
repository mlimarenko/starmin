import { useState } from 'react'

import type { Series, SeriesPoint } from '@/api/endpoints'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { useI18n } from '@/i18n/provider'
import { formatBytes, formatDateTime } from '@/lib/format'

const MODES = {
  imap: ['imap_appended'],
  auth: ['auth_success', 'auth_failed'],
  api: ['jmap_calls'],
  mail: ['delivered'],
  memory: ['memory_bytes'],
} as const
type Mode = keyof typeof MODES
export type MetricsHistoryMode = Mode
type Field = (typeof MODES)[Mode][number]

const STROKES = ['stroke-chart-1', 'stroke-chart-2']
const DOTS = ['fill-chart-1', 'fill-chart-2']
const SWATCHES = ['bg-chart-1', 'bg-chart-2']

function labelKey(field: Field): string {
  return field === 'memory_bytes'
    ? 'dashboard.server.memory'
    : field === 'delivered'
      ? `dashboard.trend.${field}`
      : `dashboard.activity.${field}`
}

function known(value: number | null | undefined): value is number {
  return typeof value === 'number' && Number.isFinite(value)
}

/** Preserve real elapsed time and break lines at unknown values, resets and scrape gaps. */
function segments(
  points: SeriesPoint[],
  field: Field,
  from: number,
  duration: number,
  max: number,
) {
  const runs: string[][] = []
  let run: string[] = []
  for (const point of points) {
    const value = point[field]
    if (
      point.reset_detected ||
      point.gap_detected ||
      !known(value) ||
      point.source_state.state !== 'ok'
    ) {
      if (run.length) runs.push(run)
      run = []
    }
    if (!known(value) || point.source_state.state !== 'ok') continue
    const x = Math.min(100, Math.max(0, ((Date.parse(point.polled_at) - from) / duration) * 100))
    run.push(`${x.toFixed(3)},${(48 - (value / max) * 48).toFixed(3)}`)
  }
  if (run.length) runs.push(run)
  return runs
}

/** Choose an actually stored metric, not SMTP-only fields that may never have been emitted. */
export function MetricsTrend({ series, metric }: { series: Series; metric?: Mode }) {
  const { t } = useI18n()
  const [chosen, setChosen] = useState<Mode | null>(null)
  const available = (Object.keys(MODES) as Mode[]).filter((mode) =>
    series.points.some(
      (point) =>
        point.source_state.state === 'ok' && MODES[mode].some((field) => known(point[field])),
    ),
  )
  const mode = metric ?? (chosen && available.includes(chosen) ? chosen : available[0])
  const fields: readonly Field[] = mode ? MODES[mode] : []
  let max = 1
  let usable = 0
  for (const point of series.points) {
    if (point.source_state.state !== 'ok') continue
    if (fields.some((field) => known(point[field]))) usable++
    for (const field of fields) {
      const value = point[field]
      if (known(value)) max = Math.max(max, value)
    }
  }
  const from = Date.parse(series.from)
  const duration = Math.max(1, Date.parse(series.to) - from)
  const { coverage } = series
  const coverageMessage = coverage.complete
    ? t('dashboard.coverage.complete', { window: series.window })
    : coverage.reason === 'reset'
      ? t('dashboard.coverage.reset', { window: series.window })
      : coverage.reason === 'gap'
        ? t('dashboard.coverage.gap', { window: series.window })
        : coverage.reason === 'unavailable'
          ? t('dashboard.coverage.unavailable', { window: series.window })
          : t('dashboard.coverage.partial', {
              window: series.window,
              covered: coverage.covered_seconds,
              requested: coverage.requested_seconds,
            })
  const tick = (value: number) =>
    mode === 'memory'
      ? formatBytes(value)
      : value.toLocaleString(undefined, { maximumFractionDigits: 0, notation: 'compact' })
  return (
    <Card className="gap-4 py-4">
      <CardHeader className="flex flex-col gap-2 px-4 sm:flex-row sm:items-center sm:justify-between">
        <CardTitle className="text-sm">{t('dashboard.history.title')}</CardTitle>
        {available.length > 0 && !metric ? (
          <Select value={mode} onValueChange={(value) => setChosen(value as Mode)}>
            <SelectTrigger className="w-full sm:w-48" aria-label={t('dashboard.history.metric')}>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {available.map((option) => (
                <SelectItem key={option} value={option}>
                  {t(`dashboard.history.${option}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : null}
      </CardHeader>
      <CardContent className="flex flex-col gap-4 px-4">
        {usable > 0 ? (
          <div className="flex flex-col gap-2" data-testid="metrics-history-chart">
            <div className="flex h-52 gap-2">
              <div
                className="flex w-14 shrink-0 flex-col justify-between text-right text-xs text-muted-foreground tabular-nums"
                aria-hidden
              >
                <span>{tick(max)}</span>
                <span>{tick(max / 2)}</span>
                <span>{tick(0)}</span>
              </div>
              <svg
                viewBox="0 0 100 48"
                preserveAspectRatio="none"
                className="h-full min-w-0 flex-1 overflow-visible"
                role="img"
                aria-label={t('dashboard.history.aria', {
                  metric: mode ? t(`dashboard.history.${mode}`) : '',
                  points: usable,
                  window: series.window,
                })}
              >
                {[0, 24, 48].map((y) => (
                  <line
                    key={y}
                    x1={0}
                    x2={100}
                    y1={y}
                    y2={y}
                    className="stroke-border"
                    strokeWidth={1}
                    vectorEffect="non-scaling-stroke"
                  />
                ))}
                {fields.flatMap((field, index) =>
                  segments(series.points, field, from, duration, max).map((run, runIndex) =>
                    run.length > 1 ? (
                      <polyline
                        key={`${field}-${runIndex}`}
                        points={run.join(' ')}
                        fill="none"
                        strokeWidth={2}
                        vectorEffect="non-scaling-stroke"
                        className={STROKES[index]}
                      />
                    ) : (
                      <circle
                        key={`${field}-${runIndex}`}
                        cx={Number(run[0].split(',')[0])}
                        cy={Number(run[0].split(',')[1])}
                        r={0.6}
                        className={DOTS[index]}
                      />
                    ),
                  ),
                )}
              </svg>
            </div>
            <div className="flex justify-between gap-4 pl-16 text-xs text-muted-foreground tabular-nums">
              <span>{formatDateTime(series.from)}</span>
              <span className="text-right">{formatDateTime(series.to)}</span>
            </div>
            <ul className="flex flex-wrap gap-4 text-xs text-muted-foreground">
              {fields.map((field, index) => (
                <li key={field} className="flex items-center gap-2">
                  <span className={`size-2 rounded-full ${SWATCHES[index]}`} aria-hidden />
                  {t(labelKey(field))}
                </li>
              ))}
            </ul>
            {mode !== 'memory' ? (
              <p className="text-xs text-muted-foreground">{t('dashboard.activity.note')}</p>
            ) : null}
          </div>
        ) : (
          <p className="text-sm text-muted-foreground">{t('dashboard.history.noData')}</p>
        )}
        <p className="text-xs text-muted-foreground" data-testid="metrics-coverage">
          {coverageMessage}
        </p>
      </CardContent>
    </Card>
  )
}
