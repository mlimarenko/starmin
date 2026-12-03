import { useState } from 'react'

import { Check, Copy, RefreshCw } from 'lucide-react'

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
import { useI18n } from '@/i18n/provider'
import { copyToClipboard, generatePassword } from '@/lib/format'

interface PasswordDialogProps {
  email: string
  pending?: boolean
  error?: unknown
  onClose: () => void
  onSubmit: (password: string) => void
}

/**
 * Set-password dialog with a generator and copy button; never shows a stored
 * password. Mount it only while open so each opening starts with a fresh value.
 */
export function PasswordDialog({ email, pending, error, onClose, onSubmit }: PasswordDialogProps) {
  const { t, formatError } = useI18n()
  const [password, setPassword] = useState(() => generatePassword())
  const [copied, setCopied] = useState(false)

  async function copy() {
    if (await copyToClipboard(password)) setCopied(true)
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !pending && onClose()}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{t('mailbox.setPassword')}</DialogTitle>
          <DialogDescription>{t('mailbox.setPasswordTitle', { email })}</DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault()
            if (!pending && password.length > 0) onSubmit(password)
          }}
        >
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="new-password">{t('mailbox.newPassword')}</Label>
            <div className="flex gap-2">
              <Input
                id="new-password"
                value={password}
                disabled={pending}
                onChange={(event) => {
                  setPassword(event.target.value)
                  setCopied(false)
                }}
                spellCheck={false}
                autoComplete="new-password"
                className="font-mono"
                onFocus={(event) => event.currentTarget.select()}
              />
              <Button
                type="button"
                variant="outline"
                size="icon"
                disabled={pending}
                onClick={() => {
                  setPassword(generatePassword())
                  setCopied(false)
                }}
                aria-label={t('mailboxes.generate')}
              >
                <RefreshCw className="size-4" aria-hidden />
              </Button>
              <Button
                type="button"
                variant="outline"
                size="icon"
                onClick={copy}
                disabled={pending}
                aria-label={t('common.copy')}
              >
                {copied ? (
                  <Check className="size-4" aria-hidden />
                ) : (
                  <Copy className="size-4" aria-hidden />
                )}
              </Button>
            </div>
          </div>
          {error ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError(error)}
            </p>
          ) : null}
          <DialogFooter>
            <Button type="button" variant="outline" disabled={pending} onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={pending || password.length === 0}>
              {pending ? t('common.saving') : t('common.save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
