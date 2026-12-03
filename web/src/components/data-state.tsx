import type { ReactNode } from 'react'

import { AlertCircle, Inbox } from 'lucide-react'

import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Skeleton } from '@/components/ui/skeleton'
import { useI18n } from '@/i18n/provider'

export function LoadingState({ rows = 5 }: { rows?: number }) {
  const { t } = useI18n()
  return (
    <div className="flex flex-col gap-2 py-2" role="status" aria-label={t('common.loading')}>
      {Array.from({ length: rows }, (_, index) => (
        <Skeleton key={index} className="h-8 w-full" />
      ))}
    </div>
  )
}

export function EmptyState({
  message,
  hint,
  action,
}: {
  message?: string
  hint?: string
  action?: ReactNode
}) {
  const { t } = useI18n()
  return (
    <div className="flex flex-col items-center gap-2 py-10 text-center text-sm text-muted-foreground">
      <Inbox className="size-6" aria-hidden />
      <p>{message ?? t('common.empty')}</p>
      {hint ? <p className="text-xs">{hint}</p> : null}
      {action}
    </div>
  )
}

export function ErrorState({
  error,
  onRetry,
  retrying = false,
}: {
  error: unknown
  onRetry?: () => void
  retrying?: boolean
}) {
  const { t, formatError } = useI18n()
  return (
    <Alert variant="destructive" aria-busy={retrying}>
      <AlertCircle aria-hidden />
      <AlertDescription className="gap-3">
        <p>{formatError(error)}</p>
        {onRetry ? (
          <Button type="button" variant="outline" onClick={onRetry} disabled={retrying}>
            {t('common.retry')}
          </Button>
        ) : null}
      </AlertDescription>
    </Alert>
  )
}
