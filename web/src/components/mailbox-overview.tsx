import { useState } from 'react'

import { Link } from '@tanstack/react-router'
import { Plus, X } from 'lucide-react'
import { toast } from 'sonner'

import type { AccountDetail } from '@/api/endpoints'
import { useAccountMutations } from '@/api/queries'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { useI18n } from '@/i18n/provider'
import { bytesToQuota, formatDate, quotaToBytes, type QuotaUnit } from '@/lib/format'

export function MailboxOverview({
  account,
  canManage,
}: {
  account: AccountDetail
  canManage: boolean
}) {
  const { t, formatError } = useI18n()
  const { update } = useAccountMutations(account.id)

  const [description, setDescription] = useState(account.description ?? '')
  const [quotaUnit, setQuotaUnit] = useState<QuotaUnit>('GiB')
  const [quotaValue, setQuotaValue] = useState(bytesToQuota(account.quota_bytes, 'GiB'))
  const [aliasInput, setAliasInput] = useState('')

  function saveDescription() {
    update.mutate(
      { id: account.id, body: { description } },
      { onSuccess: () => toast.success(t('mailbox.saved')) },
    )
  }

  function saveQuota() {
    update.mutate(
      { id: account.id, body: { quota_bytes: quotaToBytes(quotaValue, quotaUnit) } },
      { onSuccess: () => toast.success(t('mailbox.saved')) },
    )
  }

  function setAliases(aliases: string[]) {
    update.mutate(
      { id: account.id, body: { aliases } },
      { onSuccess: () => toast.success(t('mailbox.saved')) },
    )
  }

  return (
    <fieldset disabled={!canManage} className="grid min-w-0 gap-6 lg:grid-cols-2">
      <section className="flex flex-col gap-2">
        <h2 id="mailbox-description-label" className="text-sm font-medium">
          {t('mailbox.descriptionLabel')}
        </h2>
        <Textarea
          aria-labelledby="mailbox-description-label"
          aria-describedby="mailbox-description-hint"
          value={description}
          onChange={(event) => setDescription(event.target.value)}
          rows={3}
        />
        <p id="mailbox-description-hint" className="text-xs text-muted-foreground">
          {t('mailboxes.descriptionHint')}
        </p>
        <div className="flex gap-2">
          <Button size="sm" onClick={saveDescription} disabled={update.isPending}>
            {t('common.save')}
          </Button>
          <Button
            size="sm"
            variant="outline"
            onClick={() => {
              setDescription('')
              update.mutate(
                { id: account.id, body: { description: '' } },
                { onSuccess: () => toast.success(t('mailbox.saved')) },
              )
            }}
            disabled={update.isPending || !description}
          >
            {t('common.clear')}
          </Button>
        </div>
      </section>

      <section className="flex flex-col gap-2">
        <h2 className="text-sm font-medium">{t('mailbox.quotaLabel')}</h2>
        <div className="flex gap-2">
          <Input
            inputMode="decimal"
            value={quotaValue}
            onChange={(event) => setQuotaValue(event.target.value)}
            placeholder={t('mailboxes.unlimited')}
            aria-label={t('mailbox.quotaLabel')}
          />
          <Select
            value={quotaUnit}
            onValueChange={(value) => {
              const unit = value as QuotaUnit
              setQuotaUnit(unit)
              setQuotaValue(bytesToQuota(account.quota_bytes, unit))
            }}
          >
            <SelectTrigger className="w-24" aria-label={t('mailbox.quotaLabel')}>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="MiB">MiB</SelectItem>
              <SelectItem value="GiB">GiB</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <p className="text-xs text-muted-foreground">{t('mailbox.quotaHint')}</p>
        <div>
          <Button size="sm" onClick={saveQuota} disabled={update.isPending}>
            {t('common.save')}
          </Button>
        </div>
      </section>

      <section className="flex flex-col gap-2">
        <h2 className="text-sm font-medium">{t('mailbox.aliasesLabel')}</h2>
        <div className="flex flex-wrap gap-1.5">
          {account.aliases.length === 0 ? (
            <span className="text-sm text-muted-foreground">{t('mailboxes.noAliases')}</span>
          ) : (
            account.aliases.map((alias) => (
              <Badge key={alias} variant="secondary" className="gap-1 font-normal">
                {alias}
                <button
                  type="button"
                  onClick={() => setAliases(account.aliases.filter((item) => item !== alias))}
                  aria-label={`${t('common.delete')} ${alias}`}
                  className="rounded-full hover:text-destructive"
                >
                  <X className="size-3" aria-hidden />
                </button>
              </Badge>
            ))
          )}
        </div>
        <form
          className="flex gap-2"
          onSubmit={(event) => {
            event.preventDefault()
            const alias = aliasInput.trim()
            if (!alias || account.aliases.includes(alias)) return
            setAliases([...account.aliases, alias])
            setAliasInput('')
          }}
        >
          <Input
            value={aliasInput}
            onChange={(event) => setAliasInput(event.target.value)}
            placeholder={t('mailbox.aliasPlaceholder')}
            type="email"
            className="max-w-64"
            aria-label={t('mailbox.addAlias')}
          />
          <Button type="submit" variant="outline" size="sm" disabled={!aliasInput.trim()}>
            <Plus className="size-4" aria-hidden />
            {t('mailbox.addAlias')}
          </Button>
        </form>
      </section>

      <section className="flex flex-col gap-2">
        <h2 className="text-sm font-medium">{t('common.details')}</h2>
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
          <dt className="text-muted-foreground">{t('mailbox.createdAt')}</dt>
          <dd>{formatDate(account.created_at)}</dd>
          <dt className="text-muted-foreground">{t('auth.password')}</dt>
          <dd>{account.has_password ? t('mailbox.hasPassword') : t('mailbox.noPassword')}</dd>
          <dt className="text-muted-foreground">{t('mailbox.appCredentials')}</dt>
          <dd className="tabular-nums">{account.app_credentials}</dd>
        </dl>
      </section>

      <section className="flex flex-col gap-2 lg:col-span-2">
        <h2 className="text-sm font-medium">{t('mailbox.listsLabel')}</h2>
        {account.lists.length === 0 ? (
          <p className="text-sm text-muted-foreground">{t('mailbox.noLists')}</p>
        ) : (
          <ul className="flex flex-wrap gap-1.5">
            {account.lists.map((list) => (
              <li key={list.id}>
                <Link
                  to="/lists/$id"
                  params={{ id: list.id }}
                  className="text-sm text-primary underline-offset-4 hover:underline"
                >
                  {list.email}
                </Link>
              </li>
            ))}
          </ul>
        )}
      </section>

      {update.isError ? (
        <p role="alert" className="text-sm text-destructive lg:col-span-2">
          {formatError(update.error)}
        </p>
      ) : null}
    </fieldset>
  )
}
