import { useState } from 'react'

import { toast } from 'sonner'

import { useAccountMutations, useDomains } from '@/api/queries'
import { Button } from '@/components/ui/button'
import {
  Dialog,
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
import { generatePassword, quotaToBytes, type QuotaUnit } from '@/lib/format'

interface MailboxCreateDialogProps {
  onClose: () => void
}

/** Mount only while open so each opening starts with an empty form. */
export function MailboxCreateDialog({ onClose }: MailboxCreateDialogProps) {
  const { t, formatError } = useI18n()
  const domains = useDomains()
  const { create } = useAccountMutations()

  const [localPart, setLocalPart] = useState('')
  const [domain, setDomain] = useState('')
  const [description, setDescription] = useState('')
  const [quotaValue, setQuotaValue] = useState('')
  const [quotaUnit, setQuotaUnit] = useState<QuotaUnit>('GiB')
  const [password, setPassword] = useState('')

  const email = localPart.includes('@') ? localPart : domain ? `${localPart}@${domain}` : localPart

  function submit() {
    if (create.isPending) return
    create.mutate(
      {
        email,
        description: description || null,
        quota_bytes: quotaToBytes(quotaValue, quotaUnit),
        password: password || null,
      },
      {
        onSuccess: () => {
          toast.success(t('mailbox.saved'))
          onClose()
        },
      },
    )
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !create.isPending && onClose()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t('mailboxes.createTitle')}</DialogTitle>
          <DialogDescription>{t('mailboxes.createDescription')}</DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault()
            submit()
          }}
        >
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="new-mailbox-address">{t('mailboxes.address')}</Label>
            <div className="flex gap-2">
              <Input
                id="new-mailbox-address"
                disabled={create.isPending}
                value={localPart}
                onChange={(event) => setLocalPart(event.target.value)}
                placeholder="user"
                autoComplete="off"
                required
              />
              <Select value={domain} onValueChange={setDomain} required disabled={create.isPending}>
                <SelectTrigger className="w-40" aria-label={t('mailboxes.domain')}>
                  <SelectValue placeholder={t('mailboxes.domain')} />
                </SelectTrigger>
                <SelectContent>
                  {(domains.data ?? []).map((item) => (
                    <SelectItem key={item.id} value={item.name}>
                      {item.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="new-mailbox-description">
              {t('mailboxes.description')}{' '}
              <span className="text-muted-foreground">({t('common.optional')})</span>
            </Label>
            <Textarea
              id="new-mailbox-description"
              disabled={create.isPending}
              value={description}
              onChange={(event) => setDescription(event.target.value)}
              rows={2}
              aria-describedby="new-mailbox-description-hint"
            />
            <p id="new-mailbox-description-hint" className="text-xs text-muted-foreground">
              {t('mailboxes.descriptionHint')}
            </p>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="new-mailbox-quota">{t('mailboxes.quota')}</Label>
            <div className="flex gap-2">
              <Input
                id="new-mailbox-quota"
                disabled={create.isPending}
                inputMode="decimal"
                value={quotaValue}
                onChange={(event) => setQuotaValue(event.target.value)}
                placeholder={t('mailboxes.unlimited')}
              />
              <Select
                value={quotaUnit}
                onValueChange={(value) => setQuotaUnit(value as QuotaUnit)}
                disabled={create.isPending}
              >
                <SelectTrigger className="w-24" aria-label={t('mailboxes.quota')}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="MiB">MiB</SelectItem>
                  <SelectItem value="GiB">GiB</SelectItem>
                </SelectContent>
              </Select>
            </div>
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="new-mailbox-password">
              {t('mailboxes.initialPassword')}{' '}
              <span className="text-muted-foreground">({t('common.optional')})</span>
            </Label>
            <div className="flex gap-2">
              <Input
                id="new-mailbox-password"
                disabled={create.isPending}
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                spellCheck={false}
                autoComplete="new-password"
              />
              <Button
                type="button"
                variant="outline"
                disabled={create.isPending}
                onClick={() => setPassword(generatePassword())}
              >
                {t('mailboxes.generate')}
              </Button>
            </div>
          </div>
          {create.isError ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(create.error)}
            </p>
          ) : null}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose} disabled={create.isPending}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={create.isPending || !domain || !localPart}>
              {create.isPending ? t('common.creating') : t('common.create')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
