import { useState } from 'react'

import { createApiToken } from '@/api/endpoints'
import type { Capability, CreatedToken, TokenList } from '@/api/endpoints'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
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
import { useI18n } from '@/i18n/provider'

function expiresAfter(days: number): string {
  return new Date(Date.now() + days * 86_400_000).toISOString()
}

export function TokenCreateDialog({
  capabilities,
  onClose,
  onCreated,
}: {
  capabilities: TokenList['capabilities']
  onClose: () => void
  onCreated: (token: CreatedToken) => void
}) {
  const { t, formatError } = useI18n()
  const [name, setName] = useState('')
  const [days, setDays] = useState('30')
  const [selected, setSelected] = useState<Capability[]>([])
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const available = capabilities.filter((item) => item.available).map((item) => item.id)
  const effective = selected.filter((id) => available.includes(id))

  async function submit(expiresAt: string) {
    if (!name.trim() || effective.length === 0 || pending) return
    setPending(true)
    setError(null)
    try {
      // Keep the one-time secret in component memory, never in the query/mutation cache.
      const token = await createApiToken({
        name: name.trim(),
        capabilities: effective,
        expires_at: expiresAt,
      })
      onCreated(token)
    } catch (cause) {
      setError(cause)
    } finally {
      setPending(false)
    }
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !pending) onClose()
      }}
    >
      <DialogContent className="max-h-[90dvh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{t('tokens.create')}</DialogTitle>
          <DialogDescription>{t('tokens.scopeHint')}</DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault()
            void submit(expiresAfter(Number(days)))
          }}
        >
          <div className="flex flex-col gap-2">
            <Label htmlFor="token-name">{t('tokens.name')}</Label>
            <Input
              id="token-name"
              name="name"
              autoComplete="off"
              autoFocus
              required
              maxLength={80}
              value={name}
              onChange={(event) => setName(event.target.value)}
              disabled={pending}
            />
          </div>
          <div className="flex flex-col gap-2">
            <Label htmlFor="token-expiry">{t('tokens.lifetime')}</Label>
            <Select value={days} onValueChange={setDays} disabled={pending}>
              <SelectTrigger id="token-expiry">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {[7, 30, 90, 365].map((value) => (
                  <SelectItem key={value} value={String(value)}>
                    {t('tokens.days', { count: value })}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <fieldset className="flex min-w-0 flex-col gap-2" disabled={pending}>
            <legend className="mb-2 text-sm font-medium">{t('tokens.permissions')}</legend>
            <div className="flex flex-wrap gap-2">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={pending || available.length === 0}
                onClick={() => setSelected(available)}
              >
                {t('tokens.selectAvailable')}
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={pending || effective.length === 0}
                onClick={() => setSelected([])}
              >
                {t('tokens.clearSelection')}
              </Button>
            </div>
            <div className="grid gap-2 sm:grid-cols-2">
              {capabilities.map(({ id, available: allowed }) => (
                <div key={id} className="flex items-start gap-2 rounded-md border p-2">
                  <Checkbox
                    id={`token-scope-${id}`}
                    checked={effective.includes(id)}
                    disabled={pending || !allowed}
                    aria-describedby={!allowed ? `token-scope-${id}-hint` : undefined}
                    onCheckedChange={(checked) =>
                      setSelected((current) =>
                        checked === true
                          ? [...current.filter((value) => value !== id), id]
                          : current.filter((value) => value !== id),
                      )
                    }
                  />
                  <div className="flex min-w-0 flex-col gap-1">
                    <Label
                      htmlFor={`token-scope-${id}`}
                      className={!allowed ? 'text-muted-foreground' : ''}
                    >
                      {t(`tokens.capabilities.${id}`)}
                    </Label>
                    {!allowed ? (
                      <p id={`token-scope-${id}-hint`} className="text-xs text-muted-foreground">
                        {t('tokens.unavailable')}
                      </p>
                    ) : null}
                  </div>
                </div>
              ))}
            </div>
          </fieldset>
          <p className="text-sm text-muted-foreground">{t('tokens.revocationHint')}</p>
          {error ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(error)}
            </p>
          ) : null}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose} disabled={pending}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={pending || !name.trim() || effective.length === 0}>
              {t(pending ? 'common.saving' : 'tokens.create')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
