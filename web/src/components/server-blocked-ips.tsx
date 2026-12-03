import { useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import { blockedIps, unblockIp, runServerAction, type BlockedIpView } from '@/api/endpoints'
import { isApiError } from '@/api/client'
import { ErrorState, LoadingState } from '@/components/data-state'
import { LocalDataTable } from '@/components/table/controls'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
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
import { formatDateTime } from '@/lib/format'

export function ServerBlockedIps({ canUnblock }: { canUnblock: boolean }) {
  const { t, translateCode } = useI18n()
  const client = useQueryClient()
  const [selected, setSelected] = useState<BlockedIpView | null>(null)
  const [confirmation, setConfirmation] = useState('')
  const [confirmReload, setConfirmReload] = useState(false)
  const [mustRead, setMustRead] = useState(false)
  const requestPending = useRef(false)
  const blocks = useQuery({
    queryKey: ['server', 'blocked-ips'],
    queryFn: blockedIps,
    retry: false,
    refetchOnWindowFocus: false,
  })
  const unblock = useMutation({
    mutationFn: (entry: BlockedIpView) =>
      unblockIp(entry.id, { expected: entry, confirm_address: entry.address }),
    retry: false,
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ['server', 'blocked-ips'] })
    },
    onError: () => {
      setMustRead(true)
      void client.invalidateQueries({ queryKey: ['server', 'blocked-ips'] })
    },
    onSettled: () => {
      requestPending.current = false
      setSelected(null)
      setConfirmation('')
    },
  })
  const reload = useMutation({
    mutationFn: () => runServerAction('reload-blocked-ips'),
    retry: false,
    onSuccess: () => {
      unblock.reset()
      void client.invalidateQueries({ queryKey: ['server', 'blocked-ips'] })
    },
  })
  const pending = unblock.isPending || reload.isPending
  const readAgain = async () => {
    const result = await blocks.refetch()
    if (result.isSuccess) setMustRead(false)
  }
  const reason = (value: string) => {
    const key = 'server.blocks.reasons.' + value
    const translated = t(key)
    return translated === key ? t('server.blocks.otherReason', { reason: value }) : translated
  }
  const expiryState = (entry: BlockedIpView) =>
    entry.expires_at && Date.parse(entry.expires_at) <= blocks.dataUpdatedAt ? 'expired' : 'active'
  return (
    <section className="flex min-h-0 min-w-0 flex-col gap-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="flex min-w-0 flex-col gap-1">
          <h2 className="text-base font-semibold">{t('server.blocks.title')}</h2>
          {blocks.data ? (
            <p className="text-xs text-muted-foreground">
              {t('server.blocks.asOf', {
                at: formatDateTime(new Date(blocks.dataUpdatedAt).toISOString()),
              })}
            </p>
          ) : null}
        </div>
        <Button
          variant="outline"
          disabled={pending || blocks.isFetching}
          onClick={() => void readAgain()}
        >
          {t('common.refresh')}
        </Button>
      </div>
      {blocks.isPending ? <LoadingState /> : null}
      {blocks.isError ? <ErrorState error={blocks.error} onRetry={() => void readAgain()} /> : null}
      {unblock.isError ? (
        <div role="alert" className="flex flex-col gap-2 text-sm text-destructive">
          <p>
            {(isApiError(unblock.error) && translateCode(unblock.error.code)) ||
              t('server.blocks.unknown')}
          </p>
          <p>{t('server.blocks.recovery')}</p>
          {canUnblock ? (
            <Button
              variant="outline"
              className="self-start"
              disabled={pending || mustRead || blocks.isFetching}
              onClick={() => setConfirmReload(true)}
            >
              {t('server.actions.names.reload-blocked-ips')}
            </Button>
          ) : null}
        </div>
      ) : null}
      {unblock.isSuccess ? (
        <p role="status" className="text-sm">
          {t('server.blocks.success', { address: unblock.variables.address })}
        </p>
      ) : null}
      {reload.isSuccess || reload.isError ? (
        <p role={reload.isError ? 'alert' : 'status'} className="text-sm">
          {t(reload.isError ? 'server.actions.error' : 'server.actions.acknowledged')}
        </p>
      ) : null}
      {blocks.data && !blocks.isError ? (
        <LocalDataTable
          data={blocks.data.items}
          rowKey={(entry) => entry.id}
          emptyMessage={t('server.blocks.empty')}
          selectable
          exportFilename="blocked-ips"
          columns={[
            { id: 'address', header: t('server.blocks.address') },
            {
              id: 'reason',
              header: t('server.blocks.reason'),
              filterLabel: reason,
              cell: (entry) => reason(entry.reason),
            },
            {
              id: 'created_at',
              header: t('server.blocks.created'),
              dataType: 'date',
              cell: (entry) => formatDateTime(entry.created_at),
            },
            {
              id: 'expires_at',
              header: t('server.blocks.expires'),
              dataType: 'date',
              cell: (entry) =>
                entry.expires_at ? formatDateTime(entry.expires_at) : t('server.blocks.permanent'),
            },
            {
              id: 'status',
              header: t('server.blocks.status'),
              accessor: expiryState,
              filterLabel: (value) => t('server.blocks.' + value),
              cell: (entry) => t('server.blocks.' + expiryState(entry)),
            },
          ]}
          renderActions={
            canUnblock
              ? (entry) => (
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={pending || blocks.isFetching || mustRead}
                    aria-label={t('server.blocks.unblockAddress', { address: entry.address })}
                    onClick={() => {
                      setSelected(entry)
                      setConfirmation('')
                    }}
                  >
                    {t('server.blocks.unblock')}
                  </Button>
                )
              : undefined
          }
        />
      ) : null}
      <AlertDialog
        open={selected !== null}
        onOpenChange={(open) => {
          if (!open && !pending) setSelected(null)
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t('server.blocks.unblockAddress', { address: selected?.address ?? '' })}
            </AlertDialogTitle>
            <AlertDialogDescription>{t('server.blocks.confirmHint')}</AlertDialogDescription>
          </AlertDialogHeader>
          <div className="flex flex-col gap-2">
            <Label htmlFor="unblock-address">{t('server.blocks.typeAddress')}</Label>
            <Input
              id="unblock-address"
              value={confirmation}
              autoComplete="off"
              spellCheck={false}
              disabled={pending}
              onChange={(event) => setConfirmation(event.target.value)}
            />
          </div>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={pending}>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              disabled={
                !canUnblock ||
                !selected ||
                confirmation !== selected.address ||
                pending ||
                mustRead ||
                blocks.isFetching
              }
              onClick={(event) => {
                event.preventDefault()
                if (
                  selected &&
                  confirmation === selected.address &&
                  canUnblock &&
                  !pending &&
                  !mustRead &&
                  !requestPending.current
                ) {
                  requestPending.current = true
                  unblock.mutate(selected)
                }
              }}
            >
              {t(pending ? 'common.saving' : 'server.blocks.unblock')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
      <AlertDialog open={confirmReload} onOpenChange={setConfirmReload}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('server.actions.names.reload-blocked-ips')}</AlertDialogTitle>
            <AlertDialogDescription>{t('server.blocks.reloadHint')}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              disabled={!canUnblock || pending || mustRead}
              onClick={() => {
                if (canUnblock && !pending && !mustRead) reload.mutate()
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
