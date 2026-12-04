import { useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { isApiError } from '@/api/client'
import {
  createNativeDomain,
  nativeDomainDnsZone,
  nativeDomainInventory,
  updateNativeDomain,
} from '@/api/endpoints'
import type {
  DkimPolicy,
  DomainInventory,
  NativeDomain,
  RsaKeySize,
  UpdateDomain,
} from '@/api/generated/types.gen'
import { queryKeys } from '@/api/queries'
import { ErrorState, LoadingState } from '@/components/data-state'
import { LocalDataTable } from '@/components/table/controls'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { useI18n } from '@/i18n/provider'
import { formatDateTime } from '@/lib/format'

const inventoryKey = ['server', 'domains'] as const
const rsaKeySizes = ['rsa2048', 'rsa3072', 'rsa4096'] as const satisfies readonly RsaKeySize[]
type DomainDialog = { kind: 'create' } | { kind: 'edit' | 'zone'; domain: NativeDomain }

export function ServerDomains({ canEdit }: { canEdit: boolean }) {
  const { t } = useI18n()
  const client = useQueryClient()
  const trigger = useRef<HTMLButtonElement>(null)
  const heading = useRef<HTMLHeadingElement>(null)
  const [dialog, setDialog] = useState<DomainDialog | null>(null)
  const [saved, setSaved] = useState(false)
  const [mustRead, setMustRead] = useState(false)
  const query = useQuery({ queryKey: inventoryKey, queryFn: nativeDomainInventory, retry: false })
  const canWrite = canEdit && query.isSuccess && !query.isFetching && !mustRead
  const domainNames = new Map(query.data?.domains.map((domain) => [domain.id, domain.name]))
  const policyLabel = (policy: DkimPolicy) =>
    policy.mode === 'manual'
      ? t('server.domains.manual')
      : t('server.domains.automaticRsa', { bits: policy.rsa_key_size.slice(3) })

  async function reread() {
    const result = await query.refetch()
    if (result.isSuccess) setMustRead(false)
  }

  function show(next: DomainDialog, button: HTMLButtonElement) {
    trigger.current = button
    setSaved(false)
    setDialog(next)
  }

  function restoreFocus() {
    const button = trigger.current
    if (button?.isConnected && !button.disabled) button.focus()
    else heading.current?.focus()
  }

  function onSaved(domain: NativeDomain) {
    client.setQueryData<DomainInventory>(inventoryKey, (inventory) =>
      inventory
        ? {
            ...inventory,
            domains: [...inventory.domains.filter((row) => row.id !== domain.id), domain].sort(
              (left, right) => left.name.localeCompare(right.name),
            ),
          }
        : undefined,
    )
    setDialog(null)
    setSaved(true)
    void client.invalidateQueries({ queryKey: queryKeys.domains })
  }

  return (
    <section className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 ref={heading} tabIndex={-1} className="text-base font-semibold">
          {t('server.domains.title')}
        </h2>
        {canEdit && query.isSuccess ? (
          <Button
            disabled={!canWrite}
            onClick={(event) => {
              if (!canWrite) return
              show({ kind: 'create' }, event.currentTarget)
            }}
          >
            {t('server.domains.create')}
          </Button>
        ) : null}
      </div>
      {saved ? <p role="status">{t('server.domains.saved')}</p> : null}
      {mustRead && query.isFetching ? <p role="status">{t('common.loading')}</p> : null}
      {query.isPending ? <LoadingState /> : null}
      {query.isError ? (
        <ErrorState error={query.error} onRetry={() => void reread()} retrying={query.isFetching} />
      ) : null}
      {query.isSuccess ? (
        <>
          <p className="text-sm text-muted-foreground">{t('server.domains.registryHint')}</p>
          <LocalDataTable
            data={query.data.domains}
            rowKey={(row) => row.id}
            emptyMessage={t('server.domains.empty')}
            columns={[
              { id: 'name', header: t('server.domains.name') },
              { id: 'description', header: t('server.domains.description') },
              {
                id: 'enabled',
                header: t('server.domains.enabled'),
                dataType: 'boolean',
                cell: (row) => t(row.enabled ? 'common.yes' : 'common.no'),
              },
              {
                id: 'dkim',
                header: t('server.domains.management'),
                accessor: (row) => row.dkim.mode,
                filterLabel: (value) => t('server.domains.' + value),
                cell: (row) => policyLabel(row.dkim),
              },
            ]}
            renderActions={(row) => (
              <div className="flex flex-wrap justify-end gap-2">
                <Button
                  size="sm"
                  variant="outline"
                  className="min-h-11 md:min-h-0"
                  aria-label={t('server.domains.zoneName', { name: row.name })}
                  onClick={(event) => show({ kind: 'zone', domain: row }, event.currentTarget)}
                >
                  {t('server.domains.zone')}
                </Button>
                {canEdit ? (
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={!canWrite}
                    aria-label={t('server.domains.editName', { name: row.name })}
                    onClick={(event) => {
                      if (!canWrite) return
                      show({ kind: 'edit', domain: row }, event.currentTarget)
                    }}
                  >
                    {t('common.edit')}
                  </Button>
                ) : null}
              </div>
            )}
          />
          <h3 className="font-semibold">{t('server.domains.signatures')}</h3>
          <LocalDataTable
            data={query.data.signatures}
            rowKey={(row) => row.id}
            emptyMessage={t('server.domains.noSignatures')}
            columns={[
              {
                id: 'domain',
                header: t('server.domains.name'),
                accessor: (row) => domainNames.get(row.domain_id) ?? row.domain_id,
              },
              { id: 'selector', header: t('server.domains.selector') },
              { id: 'algorithm', header: t('server.domains.algorithm') },
              { id: 'stage', header: t('server.domains.stage') },
              {
                id: 'created_at',
                header: t('server.domains.created'),
                dataType: 'date',
                cell: (row) => formatDateTime(row.created_at),
              },
              {
                id: 'next_transition_at',
                header: t('server.domains.transition'),
                dataType: 'date',
                cell: (row) =>
                  row.next_transition_at ? formatDateTime(row.next_transition_at) : '—',
              },
            ]}
          />
        </>
      ) : null}
      {dialog?.kind === 'zone' ? (
        <DomainZone
          domain={dialog.domain}
          onClose={() => setDialog(null)}
          onRestoreFocus={restoreFocus}
        />
      ) : dialog ? (
        <DomainEditor
          domain={dialog.kind === 'edit' ? dialog.domain : undefined}
          onClose={(needsRead) => {
            setDialog(null)
            if (needsRead) {
              setMustRead(true)
              void reread()
            }
          }}
          onRestoreFocus={restoreFocus}
          onSaved={onSaved}
        />
      ) : null}
    </section>
  )
}

function DomainZone({
  domain,
  onClose,
  onRestoreFocus,
}: {
  domain: NativeDomain
  onClose: () => void
  onRestoreFocus: () => void
}) {
  const { t } = useI18n()
  const zone = useQuery({
    queryKey: [...inventoryKey, 'dns-zone', domain.id],
    queryFn: ({ signal }) => nativeDomainDnsZone(domain.id, signal),
    retry: false,
    gcTime: 0,
  })

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent
        className="min-w-0 max-h-[85dvh] overflow-y-auto sm:max-w-2xl"
        showCloseButton={false}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          onRestoreFocus()
        }}
      >
        <DialogHeader>
          <DialogTitle className="wrap-anywhere">
            {t('server.domains.zoneName', { name: zone.data?.name ?? domain.name })}
          </DialogTitle>
          <DialogDescription>{t('server.domains.zoneHint')}</DialogDescription>
        </DialogHeader>
        {zone.isPending ? <LoadingState /> : null}
        {zone.isError ? (
          <ErrorState
            error={zone.error}
            onRetry={() => void zone.refetch()}
            retrying={zone.isFetching}
          />
        ) : null}
        {zone.isSuccess ? (
          zone.data.zone_file ? (
            <div className="grid min-w-0 gap-2">
              <Label htmlFor="domain-zone-file">{t('server.domains.zoneFile')}</Label>
              <Textarea
                id="domain-zone-file"
                className="min-w-0 max-h-[50dvh] resize-none font-mono"
                readOnly
                spellCheck={false}
                value={zone.data.zone_file}
              />
            </div>
          ) : (
            <p className="text-sm text-muted-foreground">{t('server.domains.zoneEmpty')}</p>
          )
        ) : null}
        <DialogFooter>
          <DialogClose asChild>
            <Button className="min-h-11 md:min-h-0" variant="outline">
              {t('common.close')}
            </Button>
          </DialogClose>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function DomainEditor({
  domain,
  onClose,
  onRestoreFocus,
  onSaved,
}: {
  domain?: NativeDomain
  onClose: (reread?: boolean) => void
  onRestoreFocus: () => void
  onSaved: (domain: NativeDomain) => void
}) {
  const { t, translateCode } = useI18n()
  const [name, setName] = useState(domain?.name ?? '')
  const [description, setDescription] = useState(domain?.description ?? '')
  const [enable, setEnable] = useState(false)
  const expectedSize = domain?.dkim.mode === 'automatic' ? domain.dkim.rsa_key_size : undefined
  const [rsaSize, setRsaSize] = useState(expectedSize)
  const changed: UpdateDomain = { name }
  if (domain && description.trim() !== (domain.description ?? '')) {
    changed.description = description.trim()
  }
  if (domain && !domain.enabled && enable) changed.enable = true
  if (expectedSize && rsaSize && rsaSize !== expectedSize) {
    changed.dkim_rsa_size = { expected: expectedSize, size: rsaSize }
  }
  const ready =
    name.trim().length > 0 &&
    (!domain || changed.description !== undefined || enable || changed.dkim_rsa_size !== undefined)
  const save = useMutation({
    mutationFn: () =>
      domain ? updateNativeDomain(domain.id, changed) : createNativeDomain({ name, description }),
    onSuccess: onSaved,
  })
  const reread =
    save.isError &&
    (!isApiError(save.error) ||
      save.error.status === 0 ||
      save.error.status >= 500 ||
      save.error.code === 'domains.save_unknown' ||
      save.error.code === 'domains.changed')
  const close = () => onClose(reread)

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !save.isPending) close()
      }}
    >
      <DialogContent
        className="max-h-[90dvh] overflow-y-auto"
        showCloseButton={false}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          onRestoreFocus()
        }}
      >
        <DialogHeader>
          <DialogTitle>
            {domain
              ? t('server.domains.editName', { name: domain.name })
              : t('server.domains.create')}
          </DialogTitle>
          <DialogDescription>
            {t(domain ? 'server.domains.editHint' : 'server.domains.createHint')}
          </DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault()
            if (ready && !save.isPending && !reread) save.mutate()
          }}
        >
          {!domain ? (
            <div className="grid gap-2">
              <Label htmlFor="native-domain-name">{t('server.domains.name')}</Label>
              <Input
                id="native-domain-name"
                required
                maxLength={253}
                value={name}
                disabled={save.isPending}
                onChange={(event) => setName(event.target.value)}
                placeholder="example.com"
              />
            </div>
          ) : null}
          <div className="grid gap-2">
            <Label htmlFor="native-domain-description">{t('server.domains.description')}</Label>
            <Textarea
              id="native-domain-description"
              maxLength={4096}
              value={description}
              disabled={save.isPending}
              onChange={(event) => setDescription(event.target.value)}
            />
          </div>
          {expectedSize ? (
            <div className="grid gap-2">
              <Label htmlFor="domain-rsa-size">{t('server.domains.rsaKeySize')}</Label>
              <Select
                value={rsaSize}
                disabled={save.isPending || reread}
                onValueChange={(value) => setRsaSize(rsaKeySizes.find((size) => size === value))}
              >
                <SelectTrigger id="domain-rsa-size" aria-describedby="domain-rsa-hint">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {rsaKeySizes.map((size) => (
                    <SelectItem key={size} value={size}>
                      {size.slice(3)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <p id="domain-rsa-hint" className="text-sm text-muted-foreground">
                {t('server.domains.rsaKeySizeHint')}
              </p>
            </div>
          ) : null}
          {domain && !domain.enabled ? (
            <Label className="flex items-center gap-2">
              <Checkbox
                checked={enable}
                disabled={save.isPending || reread}
                onCheckedChange={(checked) => setEnable(checked === true)}
              />
              {t('server.domains.enable')}
            </Label>
          ) : null}
          {reread ? (
            <p role="alert" className="text-sm text-destructive">
              {translateCode('domains.save_unknown')}
            </p>
          ) : save.isError ? (
            <ErrorState error={save.error} />
          ) : null}
          <DialogFooter>
            <Button type="button" variant="outline" disabled={save.isPending} onClick={close}>
              {t(reread ? 'server.reread' : 'common.cancel')}
            </Button>
            {!reread ? (
              <Button type="submit" disabled={!ready || save.isPending}>
                {t(save.isPending ? 'common.saving' : domain ? 'common.save' : 'common.create')}
              </Button>
            ) : null}
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
