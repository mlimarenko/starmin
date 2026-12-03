import { useState } from 'react'
import { useMutation } from '@tanstack/react-query'

import { runServerAction } from '@/api/endpoints'
import { Button } from '@/components/ui/button'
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
import { useI18n } from '@/i18n/provider'

type Action = Parameters<typeof runServerAction>[0]

const ACTIONS = [
  'reload-settings',
  'reload-tls-certificates',
  'reload-lookup-stores',
  'reload-blocked-ips',
  'invalidate-caches',
  'invalidate-negative-caches',
  'pause-mta-queue',
  'resume-mta-queue',
] as const satisfies readonly Action[]

export function ServerActions({
  canRun,
  onSettingsReloaded,
}: {
  canRun: boolean
  onSettingsReloaded: () => void
}) {
  const { t } = useI18n()
  const [selected, setSelected] = useState<Action | null>(null)
  const action = useMutation({
    mutationFn: runServerAction,
    retry: false,
    onSuccess: (_, name) => {
      if (name === 'reload-settings') onSettingsReloaded()
    },
  })
  return (
    <section className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h2 className="text-base font-semibold">{t('server.actions.title')}</h2>
        <p className="text-sm text-muted-foreground">{t('server.actions.hint')}</p>
      </div>
      {!canRun ? <p className="text-sm text-muted-foreground">{t('server.readOnly')}</p> : null}
      <div className="flex flex-col divide-y">
        {ACTIONS.map((name) => (
          <div
            key={name}
            className="flex min-w-0 flex-col gap-2 py-4 first:pt-0 sm:flex-row sm:items-center sm:justify-between sm:gap-4"
          >
            <div className="flex min-w-0 flex-col gap-1">
              <h3 className="text-sm font-medium">{t('server.actions.names.' + name)}</h3>
              <p className="text-sm text-muted-foreground">{t('server.actions.hints.' + name)}</p>
            </div>
            <Button
              type="button"
              variant="outline"
              className="h-auto shrink-0 self-start whitespace-normal py-2 sm:self-center"
              disabled={!canRun || action.isPending}
              onClick={() => setSelected(name)}
            >
              {t('server.actions.names.' + name)}
            </Button>
          </div>
        ))}
      </div>
      {action.status !== 'idle' ? (
        <p
          role={action.isError ? 'alert' : 'status'}
          className={action.isError ? 'text-sm text-destructive' : 'text-sm'}
        >
          {t('server.actions.names.' + action.variables)}:{' '}
          {t(
            action.isPending
              ? 'server.actions.pending'
              : action.isError
                ? 'server.actions.error'
                : 'server.actions.acknowledged',
          )}
        </p>
      ) : null}
      <AlertDialog
        open={selected !== null}
        onOpenChange={(open) => {
          if (!open) setSelected(null)
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t('server.actions.confirm', {
                action: selected ? t('server.actions.names.' + selected) : '',
              })}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {selected ? t('server.actions.hints.' + selected) : ''} {t('server.actions.hint')}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              disabled={!canRun || action.isPending}
              onClick={() => {
                if (selected && canRun && !action.isPending) action.mutate(selected)
              }}
            >
              {t('common.confirm')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  )
}
