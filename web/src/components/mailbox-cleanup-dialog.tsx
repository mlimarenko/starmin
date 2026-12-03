import { useRef, useState } from 'react'

import type { CleanupPreview, CleanupResult, CleanupSelection } from '@/api/endpoints'
import { useFolders, useMailboxCleanup } from '@/api/queries'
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
import { formatBytes } from '@/lib/format'

interface Props {
  accountId: string
  email: string
  open: boolean
  onClose: () => void
  initialSelection?: Extract<CleanupSelection, { kind: 'selected' }>
  initialMode?: 'older' | 'trash'
  onExecuted?: () => void
}

export function MailboxCleanupDialog(props: Props) {
  return props.open ? (
    <CleanupForm
      key={JSON.stringify([props.accountId, props.initialSelection, props.initialMode])}
      {...props}
    />
  ) : null
}

function CleanupForm({
  accountId,
  email,
  onClose,
  initialSelection,
  initialMode,
  onExecuted,
}: Props) {
  const { t, translateCode } = useI18n()
  const folders = useFolders(accountId, true)
  const mutations = useMailboxCleanup(accountId)
  const [mode, setMode] = useState<'older' | 'trash' | 'selected'>(
    initialSelection ? 'selected' : (initialMode ?? 'older'),
  )
  const [chosenFolders, setChosenFolders] = useState<string[] | null>(null)
  const [date, setDate] = useState('')
  const [confirmation, setConfirmation] = useState('')
  const [storedPreview, setPreview] = useState<CleanupPreview | null>(null)
  const [result, setResult] = useState<CleanupResult | null>(null)
  const [error, setError] = useState<string | null>(null)
  const busy = useRef(false)
  const pending = mutations.preview.isPending || mutations.execute.isPending
  const eligible = (folders.data ?? []).filter(
    (folder) => !['sent', 'drafts', 'trash'].includes(folder.role ?? ''),
  )
  const defaultFolder = (eligible.find((folder) => folder.role === 'inbox') ?? eligible[0])?.id
  const folderIds = [...(chosenFolders ?? (defaultFolder ? [defaultFolder] : []))].sort()
  const allFolders =
    eligible.length > 0 && eligible.every((folder) => folderIds.includes(folder.id))
  const validFolders =
    !folders.isError &&
    folderIds.length > 0 &&
    folderIds.length <= 100 &&
    folderIds.every((id) => eligible.some((folder) => folder.id === id))
  const selection: CleanupSelection | null =
    mode === 'trash'
      ? { kind: 'trash' }
      : mode === 'selected'
        ? initialSelection && initialSelection.ids.length > 0
          ? initialSelection
          : null
        : validFolders && date && Number.isFinite(Date.parse(`${date}T00:00:00Z`))
          ? { kind: 'older', folder_ids: folderIds, before: `${date}T00:00:00Z` }
          : null
  const preview =
    storedPreview && JSON.stringify(storedPreview.selection) === JSON.stringify(selection)
      ? storedPreview
      : null

  function reset() {
    setPreview(null)
    setConfirmation('')
    setError(null)
    setResult(null)
  }

  async function prepare() {
    if (!selection || busy.current) return
    busy.current = true
    reset()
    try {
      setPreview(await mutations.preview.mutateAsync(selection))
    } catch (cause) {
      const code = cause && typeof cause === 'object' && 'code' in cause ? String(cause.code) : ''
      setError(translateCode(code) ?? t('cleanup.prepareFailed'))
    } finally {
      busy.current = false
    }
  }

  async function execute() {
    if (
      !preview ||
      preview.count === 0 ||
      busy.current ||
      (preview.action === 'delete-permanently' && confirmation !== email)
    )
      return
    busy.current = true
    const prepared = preview
    setPreview(null)
    setError(null)
    try {
      setResult(
        await mutations.execute.mutateAsync({
          selection: prepared.selection,
          fingerprint: prepared.fingerprint,
        }),
      )
    } catch (cause) {
      const code = cause && typeof cause === 'object' && 'code' in cause ? String(cause.code) : ''
      setError(`${translateCode(code) ?? t('cleanup.executeFailed')} ${t('cleanup.unknown')}`)
    } finally {
      busy.current = false
      onExecuted?.()
    }
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy.current) onClose()
      }}
    >
      <DialogContent
        showCloseButton={false}
        className="flex max-h-[calc(100dvh-2rem)] flex-col overflow-hidden"
        onEscapeKeyDown={(event) => {
          if (busy.current) event.preventDefault()
        }}
        onInteractOutside={(event) => {
          if (busy.current) event.preventDefault()
        }}
      >
        <DialogHeader className="shrink-0">
          <DialogTitle>{t('cleanup.title')}</DialogTitle>
          <DialogDescription className="break-all">{email}</DialogDescription>
        </DialogHeader>
        <div
          tabIndex={0}
          role="region"
          aria-label={t('cleanup.mode')}
          className="min-h-0 overflow-y-auto"
        >
          <fieldset disabled={pending} className="flex min-w-0 flex-col gap-4">
            <div className="flex flex-col gap-2">
              <Label htmlFor="cleanup-mode">{t('cleanup.mode')}</Label>
              <Select
                disabled={pending}
                value={mode}
                onValueChange={(value) => {
                  if (busy.current) return
                  reset()
                  setMode(value as typeof mode)
                }}
              >
                <SelectTrigger id="cleanup-mode">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="older">{t('cleanup.older')}</SelectItem>
                  <SelectItem value="trash">{t('cleanup.trash')}</SelectItem>
                  {initialSelection ? (
                    <SelectItem value="selected">{t('cleanup.selected')}</SelectItem>
                  ) : null}
                </SelectContent>
              </Select>
            </div>
            {mode === 'older' ? (
              <>
                <fieldset
                  className="flex min-w-0 flex-col gap-2"
                  aria-describedby="cleanup-folder-hint"
                >
                  <legend className="mb-2 text-sm font-medium">{t('mail.folders')}</legend>
                  <Label className="flex items-center gap-2">
                    <Checkbox
                      aria-label={t('cleanup.allFolders')}
                      checked={allFolders ? true : folderIds.length ? 'indeterminate' : false}
                      disabled={pending || !eligible.length || eligible.length > 100}
                      onCheckedChange={(checked) => {
                        if (busy.current) return
                        reset()
                        setChosenFolders(
                          checked === true ? eligible.map((folder) => folder.id) : [],
                        )
                      }}
                    />
                    {t('cleanup.allFolders')}
                  </Label>
                  <div className="flex max-h-40 flex-col gap-2 overflow-y-auto rounded-md border p-2">
                    {eligible.map((folder) => (
                      <Label key={folder.id} className="flex items-center gap-2 font-normal">
                        <Checkbox
                          aria-label={folder.name}
                          checked={folderIds.includes(folder.id)}
                          disabled={
                            pending || (folderIds.length >= 100 && !folderIds.includes(folder.id))
                          }
                          onCheckedChange={(checked) => {
                            if (busy.current) return
                            reset()
                            setChosenFolders(
                              checked === true
                                ? [...new Set([...folderIds, folder.id])]
                                : folderIds.filter((id) => id !== folder.id),
                            )
                          }}
                        />
                        <span className="min-w-0 break-words">{folder.name}</span>
                      </Label>
                    ))}
                  </div>
                  <p id="cleanup-folder-hint" className="text-xs text-muted-foreground">
                    {t('cleanup.foldersHint')}
                  </p>
                  <p className="text-xs text-muted-foreground">
                    {t('cleanup.folderCount', { count: folderIds.length })}
                  </p>
                </fieldset>
                <div className="flex flex-col gap-2">
                  <Label htmlFor="cleanup-date">{t('cleanup.before')}</Label>
                  <div
                    className="flex flex-wrap gap-2"
                    role="group"
                    aria-label={t('cleanup.quickDates')}
                  >
                    {[90, 180, 365].map((days) => (
                      <Button
                        key={days}
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => {
                          if (busy.current) return
                          reset()
                          const cutoff = new Date()
                          cutoff.setUTCDate(cutoff.getUTCDate() - days)
                          setDate(cutoff.toISOString().slice(0, 10))
                        }}
                      >
                        {t('cleanup.olderDays', { days })}
                      </Button>
                    ))}
                  </div>
                  <Input
                    id="cleanup-date"
                    type="date"
                    max={new Date().toISOString().slice(0, 10)}
                    value={date}
                    onChange={(event) => {
                      reset()
                      setDate(event.target.value)
                    }}
                  />
                  <p className="text-sm text-muted-foreground">{t('cleanup.dateHint')}</p>
                </div>
              </>
            ) : null}
            <p className="text-sm">
              {t(mode === 'trash' ? 'cleanup.irreversible' : 'cleanup.recoverable')}
            </p>
            {folders.isError ? <p role="alert">{t('cleanup.foldersFailed')}</p> : null}
            {preview ? (
              <div className="flex flex-col gap-2" aria-live="polite">
                <p>
                  {t('cleanup.previewSummary', {
                    count: preview.count,
                    bytes: formatBytes(preview.bytes),
                    total: preview.matched_total,
                    limit: preview.limit,
                  })}
                </p>
                {preview.has_more ? <p>{t('cleanup.more')}</p> : null}
                {preview.protected_count > 0 ? (
                  <p>{t('cleanup.protected', { count: preview.protected_count })}</p>
                ) : null}
                {preview.action === 'delete-permanently' ? (
                  <>
                    <Label htmlFor="cleanup-confirm">{t('cleanup.confirmEmail', { email })}</Label>
                    <Input
                      id="cleanup-confirm"
                      autoComplete="off"
                      value={confirmation}
                      onChange={(event) => setConfirmation(event.target.value)}
                    />
                  </>
                ) : null}
              </div>
            ) : null}
            {error ? (
              <p role="alert" className="text-sm text-destructive">
                {error}
              </p>
            ) : null}
            {result ? (
              <div role="status" className="flex flex-col gap-2">
                <p>
                  {t('cleanup.result', {
                    succeeded: result.succeeded_ids.length,
                    failed: result.failed.length,
                    skipped: result.not_attempted_ids.length,
                  })}
                </p>
                {result.failed.map((failure) => (
                  <p key={failure.id}>
                    {failure.id}: {translateCode(failure.code) ?? t('cleanup.executeFailed')}
                  </p>
                ))}
                {result.not_attempted_ids.length > 0 ? <p>{t('cleanup.unknown')}</p> : null}
              </div>
            ) : null}
          </fieldset>
        </div>
        <DialogFooter className="shrink-0 bg-background pt-2">
          <Button variant="outline" disabled={pending} onClick={onClose}>
            {t('common.close')}
          </Button>
          {preview ? (
            <Button
              variant={preview.action === 'delete-permanently' ? 'destructive' : 'default'}
              disabled={
                pending ||
                preview.count === 0 ||
                (preview.action === 'delete-permanently' && confirmation !== email)
              }
              onClick={() => void execute()}
            >
              {t(preview.action === 'delete-permanently' ? 'cleanup.purge' : 'cleanup.move')}
            </Button>
          ) : (
            <Button
              disabled={pending || !selection || folders.isLoading || folders.isError}
              onClick={() => void prepare()}
            >
              {t('cleanup.preview')}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
