import { useId, useState } from 'react'
import type { ReactNode } from 'react'

import { Plus } from 'lucide-react'
import { toast } from 'sonner'

import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from '@/components/ui/alert-dialog'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from '@/components/ui/sheet'
import { useI18n } from '@/i18n/provider'

export function SpamCreateSheet({
  title,
  children,
  active = true,
}: {
  title: string
  children: (close: () => void) => ReactNode
  active?: boolean
}) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  return (
    <Sheet open={open && active} onOpenChange={setOpen}>
      <SheetTrigger asChild>
        <Button type="button" className="mb-4">
          <Plus className="size-4" aria-hidden />
          {t('spam.editor.create')}
        </Button>
      </SheetTrigger>
      <SheetContent className="w-full overflow-y-auto sm:max-w-xl">
        <SheetHeader>
          <SheetTitle>
            {t('spam.editor.create')}: {title}
          </SheetTitle>
          <SheetDescription>{t('spam.editor.createHint')}</SheetDescription>
        </SheetHeader>
        <div className="min-w-0 px-4 pb-4">{children(() => setOpen(false))}</div>
      </SheetContent>
    </Sheet>
  )
}

export function SpamDeleteButton({
  name,
  onDelete,
  onDeleted,
}: {
  name: string
  onDelete: () => Promise<unknown>
  onDeleted?: () => void
}) {
  const { t, formatError } = useI18n()
  const [open, setOpen] = useState(false)
  const [confirmation, setConfirmation] = useState('')
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const id = useId()
  return (
    <AlertDialog
      open={open}
      onOpenChange={(value) => {
        if (pending) return
        setOpen(value)
        if (value) {
          setConfirmation('')
          setError(null)
        }
      }}
    >
      <AlertDialogTrigger asChild>
        <Button type="button" variant="destructive">
          {t('common.delete')}
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent
        onEscapeKeyDown={(event) => {
          if (pending) event.preventDefault()
        }}
      >
        <AlertDialogHeader>
          <AlertDialogTitle className="break-all">
            {t('spam.editor.deleteTitle', { name })}
          </AlertDialogTitle>
          <AlertDialogDescription>{t('spam.editor.deleteHint')}</AlertDialogDescription>
        </AlertDialogHeader>
        <form
          className="flex flex-col gap-4"
          onSubmit={async (event) => {
            event.preventDefault()
            if (pending || confirmation !== name) return
            setPending(true)
            setError(null)
            try {
              await onDelete()
              toast.success(t('spam.editor.deleted'))
              setOpen(false)
              onDeleted?.()
            } catch (problem) {
              setError(formatError(problem))
            } finally {
              setPending(false)
            }
          }}
        >
          <div className="flex min-w-0 flex-col gap-2">
            <Label htmlFor={id} className="break-all">
              {t('spam.editor.confirmName', { name })}
            </Label>
            <Input
              id={id}
              value={confirmation}
              onChange={(event) => setConfirmation(event.target.value)}
              disabled={pending}
              autoComplete="off"
              autoCapitalize="off"
              spellCheck={false}
            />
          </div>
          {error ? (
            <p role="alert" className="text-sm text-destructive">
              {error}
            </p>
          ) : null}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={pending}>{t('common.cancel')}</AlertDialogCancel>
            <Button type="submit" variant="destructive" disabled={pending || confirmation !== name}>
              {t('common.delete')}
            </Button>
          </AlertDialogFooter>
        </form>
      </AlertDialogContent>
    </AlertDialog>
  )
}
