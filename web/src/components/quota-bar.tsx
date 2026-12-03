import { Progress } from '@/components/ui/progress'
import { cn } from 'cn'
import { formatBytes, quotaPercent } from '@/lib/format'
import { useI18n } from '@/i18n/provider'

interface QuotaBarProps {
  used?: number | null
  quota?: number | null
}

export function QuotaBar({ used, quota }: QuotaBarProps) {
  const { t, lang } = useI18n()
  const percent = quotaPercent(used, quota)
  if (percent === null) {
    const unlimited = quota === null || quota === undefined || quota === 0
    return (
      <span className="text-muted-foreground" title={t('quota.unitsHint')}>
        {formatBytes(used)} / {unlimited ? t('mailboxes.unlimited') : formatBytes(quota)}
        {!unlimited && <span className="block text-xs">{t('common.unknown')}</span>}
      </span>
    )
  }
  const level =
    percent >= 95 ? 'critical' : percent >= 80 ? 'high' : percent >= 60 ? 'medium' : 'low'
  const status = percent > 100 ? 'exceeded' : percent === 100 ? 'full' : level
  const percentage = `${new Intl.NumberFormat(lang, { maximumFractionDigits: 1 }).format(percent)}%`
  const label = t('quota.used', { percent: percentage })
  return (
    <div className="flex min-w-40 flex-col gap-1 tabular-nums" title={t('quota.unitsHint')}>
      <div className="flex items-center justify-between gap-2 whitespace-nowrap text-xs">
        <span className="text-muted-foreground">
          {formatBytes(used)} / {formatBytes(quota)}
        </span>
        <span className="shrink-0 font-medium">{percentage}</span>
      </div>
      <Progress
        value={Math.min(100, percent)}
        aria-label={t('mailbox.usedOf', { used: formatBytes(used), quota: formatBytes(quota) })}
        aria-valuetext={`${label}; ${t(`quota.${status}`)}`}
        className={cn('bg-muted', {
          '[&>[data-slot=progress-indicator]]:bg-quota-low': level === 'low',
          '[&>[data-slot=progress-indicator]]:bg-quota-medium': level === 'medium',
          '[&>[data-slot=progress-indicator]]:bg-quota-high': level === 'high',
          '[&>[data-slot=progress-indicator]]:bg-destructive': level === 'critical',
        })}
      />
    </div>
  )
}
