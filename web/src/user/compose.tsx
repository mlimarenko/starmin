import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { ApiError } from '@/api/client'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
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
import { getOperation, listIdentities, saveDraft, sendMessage, uploadAttachment } from './mail-api'
import type { Compose as ComposeMessage, ComposeAddress } from './mail-api'
import { ComposeBody } from './compose-body'
import {
  hasRichContent,
  plainToHtml,
  richToPlain,
  supportedRichMarkup,
  type BodyFormat,
} from './compose-markup'
import type { ComposeAttachment, SendResult } from '@/api/user-generated/types.gen'

function recipients(value: string): ComposeAddress[] {
  return value
    .split(/[,;]/)
    .map((email) => email.trim())
    .filter(Boolean)
    .map((email) => ({ email, name: null }))
}

function fileData(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onerror = () => reject(new Error('mail.invalid_attachment'))
    reader.onload = () => resolve(String(reader.result).split(',')[1] ?? '')
    reader.readAsDataURL(file)
  })
}

export function Compose({
  initial,
  draftId: originalDraft,
  onClose,
  onSaved,
}: {
  initial: ComposeMessage
  draftId?: string
  onClose: () => void
  onSaved: () => void
}) {
  const { t, formatError } = useI18n()
  const identities = useQuery({
    queryKey: ['mail-user', 'mail', 'identities'],
    queryFn: listIdentities,
  })
  const [compose, setCompose] = useState(initial)
  const senders = useMemo(
    () =>
      (identities.data ?? []).map(({ id, name, email }) => ({
        id,
        label: name && name !== email ? `${name} <${email}>` : email,
      })),
    [identities.data],
  )
  const selectedSender = senders.find((sender) => sender.id === compose.identity_id)
  const [recipientText, setRecipientText] = useState({
    to: (initial.to ?? []).map((address) => address.email).join(', '),
    cc: (initial.cc ?? []).map((address) => address.email).join(', '),
    bcc: (initial.bcc ?? []).map((address) => address.email).join(', '),
  })
  const [discard, setDiscard] = useState(false)
  const [visibleRecipients, setVisibleRecipients] = useState({
    cc: Boolean(initial.cc?.length),
    bcc: Boolean(initial.bcc?.length),
  })
  const latest = useRef(initial)
  const draft = useRef(originalDraft)
  const flight = useRef(false)
  const active = useRef(true)
  const partIdentities = useRef(new WeakMap<ComposeAttachment, symbol>())
  const saveFlight = useRef<Promise<string | null> | null>(null)
  const revision = useRef(0)
  const editedAt = useRef(0)
  const savedRevision = useRef(0)
  const [saved, setSaved] = useState(0)
  const [saving, setSaving] = useState(false)
  const draftBlocked = useRef(false)
  const [saveUnknown, setSaveUnknown] = useState(false)
  const [saveError, setSaveError] = useState<string | null>(null)
  const uploadingRef = useRef(false)
  const [uploading, setUploading] = useState(false)
  const [savedId, setSavedId] = useState(originalDraft)
  const [busy, setBusy] = useState(false)
  const [locked, setLocked] = useState(false)
  const [operation, setOperation] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [failed, setFailed] = useState<number | null>(null)
  const [format, setFormat] = useState<BodyFormat>(initial.html != null ? 'rich' : 'plain')
  const [convert, setConvert] = useState(false)
  const editRevision = revision.current
  const dirty = editRevision !== saved
  useEffect(() => {
    active.current = true
    return () => {
      active.current = false
    }
  }, [])

  const partIdentity = useCallback((file: ComposeAttachment) => {
    let identity = partIdentities.current.get(file)
    if (!identity) {
      identity = Symbol()
      partIdentities.current.set(file, identity)
    }
    return identity
  }, [])

  function closeComposer() {
    // Cancel queued continuations synchronously, even before the caller unmounts.
    // An already-dispatched native replacement is allowed to settle, never retried.
    active.current = false
    onClose()
  }
  // A raw rich draft outside the editor's schema stays read-only until the owner
  // explicitly converts it; the model keeps the original HTML until then.
  const blocked = useMemo(
    () => format === 'rich' && compose.html != null && !supportedRichMarkup(compose.html),
    [format, compose.html],
  )

  function update(next: ComposeMessage) {
    if (!active.current) return
    revision.current += 1
    editedAt.current = Date.now()
    latest.current = next
    setCompose(next)
    setError(null)
  }

  function changeBody(next: { html: string | null; text: string }) {
    update({ ...latest.current, html: next.html, text: next.text })
  }

  function convertToPlain() {
    update({
      ...latest.current,
      text: richToPlain(latest.current.html ?? ''),
      html: null,
      // Inline images lose their `cid:` references with the HTML, so they become
      // ordinary file attachments rather than being silently dropped.
      attachments: (latest.current.attachments ?? []).map((file) => {
        if (!file.inline) return file
        const converted = { ...file, inline: false }
        partIdentities.current.set(converted, partIdentity(file))
        return converted
      }),
    })
    setFormat('plain')
    setConvert(false)
  }

  function chooseFormat(next: BodyFormat) {
    if (next === format || busy || locked) return
    if (next === 'plain') {
      // Flattening loses formatting, so an explicit confirmation is required first.
      if (hasRichContent(latest.current.html)) setConvert(true)
      else convertToPlain()
      return
    }
    // Plain -> rich keeps the text, newlines and Unicode as paragraphs.
    update({ ...latest.current, html: plainToHtml(latest.current.text) })
    setFormat('rich')
  }

  const persist = useCallback((): Promise<string | null> => {
    if (!active.current || draftBlocked.current) return Promise.resolve(null)
    if (saveFlight.current) return saveFlight.current
    setSaving(true)
    const snapshot = latest.current
    const submittedParts = (snapshot.attachments ?? []).map(partIdentity)
    const submittedRevision = revision.current
    const request = (async () => {
      try {
        const result = await saveDraft({ compose: snapshot, previous_id: draft.current ?? null })
        if (!active.current) {
          onSaved()
          return null
        }
        if (
          typeof result.id !== 'string' ||
          !result.id ||
          !Array.isArray(result.attachments) ||
          result.attachments.length !== (snapshot.attachments ?? []).length ||
          result.attachments.some((file) => typeof file.blob_id !== 'string' || !file.blob_id)
        )
          throw new Error('Draft replacement metadata is incomplete')
        // The saved native draft owns its parts. Adopt the canonical identities it
        // reports so the next save cites the draft itself, never a forward source that
        // may already be gone.
        // Native readback follows the submitted part order. Rebind only parts that
        // still exist in the current edit. Preserve removals,
        // uploads and conversions made while the native replacement was pending.
        // Blobs identify bytes, not attachment occurrences: identical uploads may
        // have different filenames or be added again while this save is pending.
        const parts = new Map(
          submittedParts.map((identity, index) => [identity, result.attachments[index]]),
        )
        const rebound = {
          ...latest.current,
          attachments: (latest.current.attachments ?? []).map((file) => {
            const identity = partIdentity(file)
            const canonical = parts.get(identity)
            if (!canonical) return file
            const rebound = { ...canonical, ...file, blob_id: canonical.blob_id }
            partIdentities.current.set(rebound, identity)
            return rebound
          }),
          forward_of_message: null,
        }
        latest.current = rebound
        setCompose(rebound)
        draft.current = result.id
        setSavedId(result.id)
        savedRevision.current = submittedRevision
        setSaved(submittedRevision)
        setSaveError(null)
        setFailed(null)
        onSaved()
        return result.id
      } catch (cause) {
        if (!active.current) return null
        setSaveError(formatError(cause))
        setFailed(submittedRevision)
        // Unknown mutation outcomes must not be silently retried by the autosave timer.
        if (
          !(cause instanceof ApiError) ||
          cause.status === 0 ||
          cause.status === 408 ||
          cause.status >= 500
        ) {
          draftBlocked.current = true
          setSaveUnknown(true)
        }
        return null
      } finally {
        saveFlight.current = null
        if (active.current) setSaving(false)
      }
    })()
    saveFlight.current = request
    return request
  }, [formatError, onSaved, partIdentity])

  async function flush() {
    if (!active.current) return null
    if (saveFlight.current && !(await saveFlight.current)) return null
    while (revision.current !== savedRevision.current || !draft.current) {
      if (!active.current) return null
      if (!(await persist())) return null
    }
    return active.current ? (draft.current ?? null) : null
  }

  useEffect(() => {
    if (!dirty || saving || busy || locked || saveUnknown || discard || editRevision === failed)
      return
    const timer = setTimeout(
      () => void persist(),
      Math.max(0, 1200 - (Date.now() - editedAt.current)),
    )
    return () => clearTimeout(timer)
  }, [dirty, saving, busy, locked, saveUnknown, discard, editRevision, failed, persist])

  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => {
      if (dirty || busy || saving || uploading) {
        event.preventDefault()
        event.returnValue = ''
      }
    }
    window.addEventListener('beforeunload', warn)
    return () => window.removeEventListener('beforeunload', warn)
  }, [dirty, busy, saving, uploading])

  async function submit() {
    if (!active.current || locked || draftBlocked.current || flight.current || uploadingRef.current)
      return
    flight.current = true
    setBusy(true)
    const id = await flush()
    if (!id || !active.current) {
      flight.current = false
      if (active.current) setBusy(false)
      return
    }
    const key = crypto.randomUUID()
    setOperation(key)
    setLocked(true)
    setBusy(true)
    flight.current = true
    try {
      const result = await sendMessage({ operation_id: key, draft_id: id, compose: latest.current })
      showOutcome(result)
    } catch (cause) {
      // Inspect, never redispatch. Absence alone is unsafe after a transport timeout:
      // the original handler could still be running its read-only preflight.
      try {
        showOutcome(await getOperation(key))
      } catch (lookup) {
        const completedRejection =
          cause instanceof ApiError &&
          cause.status >= 400 &&
          cause.status < 500 &&
          cause.status !== 408 &&
          cause.code !== 'mail.operation_conflict'
        if (completedRejection && lookup instanceof ApiError && lookup.status === 404) {
          setLocked(false)
          setOperation(null)
          setError(formatError(cause))
        } else setError(t('personalMail.sendUnknown'))
      }
    } finally {
      flight.current = false
      setBusy(false)
    }
  }

  function showOutcome(result: SendResult) {
    if (!active.current) {
      if (result.status === 'sent') onSaved()
      return
    }
    setOperation(result.operation_id)
    if (result.status === 'rejected') {
      setLocked(false)
      setOperation(null)
      setError(t('personalMail.notSubmitted'))
    } else if (result.status === 'sent' && result.filed) {
      onSaved()
      closeComposer()
    } else
      setError(
        t(result.status === 'sent' ? 'personalMail.filingFailed' : 'personalMail.sendUnknown'),
      )
  }

  async function inspect() {
    if (!active.current || !operation || busy) return
    setBusy(true)
    try {
      const result = await getOperation(operation)
      showOutcome(result)
    } catch (cause) {
      setError(formatError(cause))
    } finally {
      setBusy(false)
    }
  }

  async function attach(file: File | undefined) {
    if (!active.current || !file || locked || flight.current || uploadingRef.current) return
    if (file.size > 25 * 1024 * 1024) {
      setError(t('personalMail.attachmentTooLarge'))
      return
    }
    setUploading(true)
    uploadingRef.current = true
    try {
      const data = await fileData(file)
      if (!active.current) return
      const result = await uploadAttachment({
        name: file.name,
        mime: file.type || 'application/octet-stream',
        data,
      })
      update({
        ...latest.current,
        attachments: [
          ...(latest.current.attachments ?? []),
          { blob_id: result.blob_id, name: result.name, mime: result.mime },
        ],
      })
    } catch (cause) {
      setError(formatError(cause))
    } finally {
      uploadingRef.current = false
      setUploading(false)
    }
  }

  const disabled = busy || locked
  async function saveAndClose() {
    if (!active.current || flight.current || draftBlocked.current || uploadingRef.current) return
    flight.current = true
    setBusy(true)
    try {
      if (await flush()) closeComposer()
    } finally {
      flight.current = false
      setBusy(false)
    }
  }
  function close() {
    if (!busy && !uploading) {
      if (dirty || saving) setDiscard(true)
      else closeComposer()
    }
  }
  return (
    <>
      <Dialog
        open
        onOpenChange={(open) => {
          if (!open) close()
        }}
      >
        <DialogContent
          className="flex max-h-[94dvh] flex-col overflow-y-auto p-4 sm:max-w-3xl sm:p-6"
          showCloseButton={false}
          onInteractOutside={(event) => {
            if (dirty || busy) event.preventDefault()
          }}
        >
          <DialogHeader>
            <DialogTitle>{t('personalMail.compose')}</DialogTitle>
            <DialogDescription className="sr-only">
              {t('personalMail.nativeDrafts')}
            </DialogDescription>
          </DialogHeader>
          <form
            className="flex min-w-0 flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault()
              void submit()
            }}
            onKeyDown={(event) => {
              // Enter in a single-line control implicitly submits the form and would
              // send the message. Only a deliberate Send activation may submit; the
              // multiline body (textarea or contenteditable) and an IME commit stay
              // untouched so newlines and composition keep working.
              if (
                event.key !== 'Enter' ||
                event.nativeEvent.isComposing ||
                event.nativeEvent.keyCode === 229
              )
                return
              const target = event.target
              if (
                target instanceof HTMLInputElement &&
                ['text', 'email', 'url', 'search', 'tel', 'password', 'number'].includes(
                  target.type,
                )
              )
                event.preventDefault()
            }}
          >
            <div className="grid min-w-0 grid-cols-[4rem_minmax(0,1fr)] items-center gap-2">
              <Label htmlFor="compose-from">{t('mail.from')}</Label>
              <Select
                value={compose.identity_id}
                disabled={disabled}
                onValueChange={(id) => update({ ...compose, identity_id: id })}
              >
                <SelectTrigger id="compose-from" className="w-full min-w-0">
                  <SelectValue className="min-w-0 flex-1 text-left">
                    <span className="truncate" title={selectedSender?.label}>
                      {selectedSender?.label}
                    </span>
                  </SelectValue>
                </SelectTrigger>
                <SelectContent position="popper" align="start" className="max-w-[calc(100vw-2rem)]">
                  {senders.map((sender) => (
                    <SelectItem
                      key={sender.id}
                      value={sender.id}
                      className="min-w-0 whitespace-normal [&>span:last-child]:min-w-0"
                    >
                      <span className="min-w-0 [overflow-wrap:anywhere]">{sender.label}</span>
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              {identities.isError ? <p role="alert">{formatError(identities.error)}</p> : null}
            </div>
            <div className="flex items-center justify-end gap-2">
              {(['cc', 'bcc'] as const).map((field) => (
                <Button
                  key={field}
                  type="button"
                  variant="ghost"
                  size="sm"
                  aria-expanded={visibleRecipients[field]}
                  aria-controls={`compose-${field}-row`}
                  disabled={disabled}
                  onClick={() =>
                    setVisibleRecipients((current) => ({ ...current, [field]: !current[field] }))
                  }
                >
                  {t(`mail.${field}`)}
                </Button>
              ))}
            </div>
            {(['to', 'cc', 'bcc'] as const).map((field) => (
              <div
                key={field}
                id={`compose-${field}-row`}
                hidden={field !== 'to' && !visibleRecipients[field]}
                className={
                  field !== 'to' && !visibleRecipients[field]
                    ? 'hidden'
                    : 'grid min-w-0 grid-cols-[4rem_minmax(0,1fr)] items-center gap-2'
                }
              >
                <Label htmlFor={`compose-${field}`}>{t(`mail.${field}`)}</Label>
                <Input
                  id={`compose-${field}`}
                  disabled={disabled}
                  value={recipientText[field]}
                  onChange={(event) => {
                    setRecipientText((current) => ({ ...current, [field]: event.target.value }))
                    update({ ...compose, [field]: recipients(event.target.value) })
                  }}
                  autoComplete="off"
                  spellCheck={false}
                  aria-describedby="compose-recipient-hint"
                />
              </div>
            ))}
            <p id="compose-recipient-hint" className="text-xs text-muted-foreground">
              {t('personalMail.recipientHint')}
            </p>
            <div className="grid min-w-0 grid-cols-[4rem_minmax(0,1fr)] items-center gap-2">
              <Label htmlFor="compose-subject">{t('mail.subject')}</Label>
              <Input
                id="compose-subject"
                disabled={disabled}
                value={compose.subject}
                maxLength={998}
                onChange={(event) => update({ ...compose, subject: event.target.value })}
              />
            </div>
            <div className="flex flex-col gap-2">
              <div className="flex flex-wrap items-center justify-end gap-2">
                <Label htmlFor="compose-format">{t('personalMail.format')}</Label>
                <Select
                  value={format}
                  disabled={disabled}
                  onValueChange={(value) => chooseFormat(value as BodyFormat)}
                >
                  <SelectTrigger id="compose-format" className="w-auto min-w-40">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="plain">{t('personalMail.plainText')}</SelectItem>
                    <SelectItem value="rich">{t('personalMail.richText')}</SelectItem>
                  </SelectContent>
                </Select>
              </div>
              {blocked ? (
                <div className="flex flex-col gap-2 rounded-md border border-destructive/40 bg-destructive/5 p-3">
                  <p role="alert" className="text-sm">
                    {t('personalMail.bodyBlocked')}
                  </p>
                  <Button
                    type="button"
                    variant="outline"
                    disabled={disabled}
                    onClick={() => setConvert(true)}
                  >
                    {t('personalMail.convertToPlain')}
                  </Button>
                </div>
              ) : null}
              <Label htmlFor="compose-body">{t('personalMail.body')}</Label>
              <ComposeBody
                format={format}
                html={compose.html ?? null}
                text={compose.text}
                disabled={disabled}
                blocked={blocked}
                onChange={changeBody}
              />
            </div>
            <div className="flex flex-col gap-2">
              <Label htmlFor="compose-attachment">{t('mail.attachments')}</Label>
              <Input
                id="compose-attachment"
                type="file"
                disabled={disabled || uploading}
                onChange={(event) => {
                  void attach(event.target.files?.[0])
                  event.target.value = ''
                }}
              />
              {uploading ? (
                <p role="status" className="text-sm text-muted-foreground">
                  {t('personalMail.uploadingAttachment')}
                </p>
              ) : null}
              <ul className="flex flex-col gap-1">
                {(compose.attachments ?? []).map((file, index) => {
                  const name = file.name ?? t('personalMail.unnamedAttachment')
                  return (
                    <li
                      key={`${file.blob_id}-${index}`}
                      className="flex items-center justify-between gap-2 text-sm"
                    >
                      <span className="truncate">
                        {name}
                        {file.inline ? ` · ${t('personalMail.inlineAttachment')}` : ''}
                      </span>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        disabled={disabled}
                        aria-label={t('personalMail.removeAttachment', { name })}
                        onClick={() =>
                          update({
                            ...compose,
                            attachments: compose.attachments?.filter((_, i) => i !== index),
                          })
                        }
                      >
                        {t('personalMail.remove')}
                      </Button>
                    </li>
                  )
                })}
              </ul>
            </div>
            {error || saveError ? (
              <p role="alert" className="text-sm text-destructive">
                {error ?? saveError}
              </p>
            ) : null}
            <div className="flex flex-col gap-2 border-t pt-4">
              <p role="status" aria-live="polite" className="text-xs text-muted-foreground">
                {t(
                  busy && !saving
                    ? 'common.loading'
                    : locked || saveUnknown
                      ? 'personalMail.inspectBeforeRetry'
                      : saving
                        ? 'common.saving'
                        : saveError
                          ? 'personalMail.draftSaveFailed'
                          : dirty
                            ? 'personalMail.unsaved'
                            : savedId
                              ? 'personalMail.draftSaved'
                              : 'personalMail.newDraft',
                )}
              </p>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="submit"
                  disabled={
                    disabled ||
                    saveUnknown ||
                    uploading ||
                    !compose.identity_id ||
                    !(compose.to?.length || compose.cc?.length || compose.bcc?.length)
                  }
                >
                  {t('personalMail.send')}
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  disabled={busy || uploading}
                  onClick={close}
                  className="ml-auto"
                >
                  {t('common.close')}
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  disabled={disabled || saveUnknown || uploading || !dirty}
                  onClick={() => void flush()}
                >
                  {t('personalMail.saveDraft')}
                </Button>
                {operation ? (
                  <Button
                    type="button"
                    variant="outline"
                    disabled={busy}
                    onClick={() => void inspect()}
                  >
                    {t('personalMail.inspectSend')}
                  </Button>
                ) : null}
              </div>
            </div>
          </form>
        </DialogContent>
      </Dialog>
      <AlertDialog open={discard} onOpenChange={setDiscard}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('personalMail.discardTitle')}</AlertDialogTitle>
            <AlertDialogDescription>{t('personalMail.discardDescription')}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <Button
              type="button"
              disabled={busy || saveUnknown || uploading}
              onClick={() => void saveAndClose()}
            >
              {t('personalMail.saveAndClose')}
            </Button>
            <AlertDialogAction variant="destructive" disabled={busy} onClick={closeComposer}>
              {t('personalMail.discard')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
      <AlertDialog open={convert} onOpenChange={setConvert}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('personalMail.convertTitle')}</AlertDialogTitle>
            <AlertDialogDescription>
              {t('personalMail.convertDescription')}
              {compose.attachments?.some((file) => file.inline)
                ? ` ${t('personalMail.convertInlineDescription')}`
                : ''}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction onClick={convertToPlain}>
              {t('personalMail.convertConfirm')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  )
}
