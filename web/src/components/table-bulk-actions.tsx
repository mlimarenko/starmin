import { useId, useState } from 'react'
import { CheckSquare } from 'lucide-react'

import { ActionGroup } from '@/components/ui/action-group'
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
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { useI18n } from '@/i18n/provider'
import type { BulkRunSummary } from '@/lib/bulk-runner'

export interface BulkActionTarget {
  id: string
  label?: string
}

export interface BulkActionDefinition<T extends BulkActionTarget> {
  id: string
  label: string
  icon?: React.ComponentType<{ className?: string }>
  variant?: 'default' | 'destructive' | 'outline' | 'secondary' | 'ghost'
  confirmTitle: (count: number) => string
  confirmDescription?: (count: number) => string
  renderCustomContent?: (targets: readonly T[]) => React.ReactNode
  onExecute: (targets: readonly T[]) => void
}

export interface TableBulkActionsProps<T extends BulkActionTarget> {
  targets: readonly T[]
  actions: readonly BulkActionDefinition<T>[]
  pending: boolean
  result: BulkRunSummary | null
  error: unknown
  onClearResult: () => void
  onClearSelection: () => void
  onExportCsv?: () => void
  exportLabel?: string
  scopeHint?: string
}

export function TableBulkActions<T extends BulkActionTarget>({
  targets,
  actions,
  pending,
  result,
  error,
  onClearResult,
  onClearSelection,
  onExportCsv,
  exportLabel,
  scopeHint,
}: TableBulkActionsProps<T>) {
  const { t, formatError } = useI18n()
  const confirmationInputId = useId()
  const [confirmation, setConfirmation] = useState<{
    action: BulkActionDefinition<T>
    targets: readonly T[]
    selectionKey: string
    typedCount: string
  } | null>(null)
  const selectionKey = JSON.stringify(targets)
  if (confirmation && confirmation.selectionKey !== selectionKey) setConfirmation(null)
  const activeDialogAction =
    confirmation?.selectionKey === selectionKey ? confirmation.action : undefined
  const confirmedTargets = confirmation?.targets ?? []
  const requiresTypedCount = activeDialogAction?.variant === 'destructive'
  const confirmed =
    !requiresTypedCount || confirmation?.typedCount === String(confirmedTargets.length)

  if (targets.length === 0 && result === null && error === null) {
    return null
  }

  const count = targets.length

  return (
    <>
      {count > 0 ? (
        <ActionGroup
          role="group"
          aria-label={t('common.actions')}
          className="shrink-0 rounded-md border bg-background px-2 py-1.5"
        >
          <div className="flex flex-wrap items-center gap-1.5">
            <CheckSquare className="size-4 text-primary" aria-hidden />
            <span className="text-sm font-medium">{t('common.selectedCount', { count })}</span>
            {scopeHint ? (
              <span className="text-xs text-muted-foreground">({scopeHint})</span>
            ) : null}
          </div>

          <Button size="xs" variant="ghost" disabled={pending} onClick={onClearSelection}>
            {t('mailboxes.bulk.clear')}
          </Button>

          <ActionGroup align="end" className="ml-auto">
            {actions.map((action) => {
              const Icon = action.icon
              return (
                <Button
                  key={action.id}
                  size="sm"
                  variant={action.variant ?? 'outline'}
                  disabled={pending}
                  onClick={() =>
                    setConfirmation({ action, targets: [...targets], selectionKey, typedCount: '' })
                  }
                >
                  {Icon ? <Icon className="size-4" aria-hidden /> : null}
                  {action.label}
                </Button>
              )
            })}

            {onExportCsv ? (
              <Button size="sm" variant="outline" disabled={pending} onClick={onExportCsv}>
                {exportLabel ?? t('common.download')}
              </Button>
            ) : null}

            {pending ? (
              <span role="status" className="text-sm text-muted-foreground">
                {t('mailboxes.bulk.applying')}
              </span>
            ) : null}
          </ActionGroup>
        </ActionGroup>
      ) : null}

      {error ? (
        <p role="alert" className="text-sm text-destructive">
          {formatError(error)}
        </p>
      ) : null}

      {result ? <TableBulkResult result={result} onClear={onClearResult} /> : null}

      {activeDialogAction ? (
        <AlertDialog
          open={true}
          onOpenChange={(open) => {
            if (!open) setConfirmation(null)
          }}
        >
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>
                {activeDialogAction.confirmTitle(confirmedTargets.length)}
              </AlertDialogTitle>
              {activeDialogAction.confirmDescription ? (
                <AlertDialogDescription>
                  {activeDialogAction.confirmDescription(confirmedTargets.length)}
                </AlertDialogDescription>
              ) : null}
            </AlertDialogHeader>

            <ul className="max-h-40 overflow-y-auto rounded-md border p-2 text-sm">
              {confirmedTargets.map((target) => (
                <li key={target.id} className="truncate">
                  {target.label ?? target.id}
                </li>
              ))}
            </ul>

            {activeDialogAction.renderCustomContent
              ? activeDialogAction.renderCustomContent(confirmedTargets)
              : null}

            {requiresTypedCount ? (
              <div className="grid gap-2">
                <Label htmlFor={confirmationInputId}>
                  {t('common.confirmCount', { count: confirmedTargets.length })}
                </Label>
                <Input
                  id={confirmationInputId}
                  inputMode="numeric"
                  autoComplete="off"
                  value={confirmation?.typedCount ?? ''}
                  disabled={pending}
                  onChange={(event) => {
                    const typedCount = event.target.value
                    setConfirmation((current) => (current ? { ...current, typedCount } : current))
                  }}
                />
              </div>
            ) : null}

            <AlertDialogFooter>
              <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
              <AlertDialogAction
                disabled={pending || !confirmed}
                onClick={() => {
                  if (pending || !confirmed) return
                  const action = activeDialogAction
                  setConfirmation(null)
                  action.onExecute(confirmedTargets)
                }}
              >
                {t('common.confirm')}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      ) : null}
    </>
  )
}

/** Same per-target outcome presentation for server batches and frontend fan-out. */
export function TableBulkResult({
  result,
  onClear,
}: {
  result: {
    succeeded: number
    failed: number
    results: readonly {
      id: string
      label?: string
      email?: string | null
      outcome: 'ok' | 'error'
      code?: string | null
    }[]
  }
  onClear: () => void
}) {
  const { t, translateCode } = useI18n()
  return (
    <div role="status" className="flex flex-col gap-2 rounded-md border px-3 py-2 text-sm">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="font-medium">
          {t('common.bulkSucceeded', { count: result.succeeded })}
          {result.failed ? `, ${t('mailboxes.bulk.failed', { count: result.failed })}` : ''}
        </span>
        <Button size="xs" variant="ghost" onClick={onClear}>
          {t('mailboxes.bulk.dismiss')}
        </Button>
      </div>
      <ul className="flex max-h-28 flex-col gap-1 overflow-y-auto sm:max-h-56">
        {result.results.map((item) => (
          <li key={item.id} className="flex items-start justify-between gap-3">
            <span className="min-w-0 break-all">{item.label ?? item.email ?? item.id}</span>
            <span
              className={
                item.outcome === 'ok'
                  ? 'shrink-0 text-muted-foreground'
                  : 'min-w-0 text-destructive'
              }
            >
              {item.outcome === 'ok'
                ? t('common.bulkOk')
                : ((item.code ? translateCode(item.code) : null) ??
                  t('mailboxes.bulk.errorUnknown'))}
            </span>
          </li>
        ))}
      </ul>
    </div>
  )
}
