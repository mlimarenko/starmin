import { useRef, useState } from 'react'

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
import { useI18n } from '@/i18n/provider'
import type { Calendar } from './calendar-api'

type CalendarImportProps = {
  calendars: Calendar[]
  defaultCalendar: string
  onSettled: () => void
  onClose: () => void
} & (
  | { source: 'file'; onImport: (calendarId: string, content: string) => Promise<void> }
  | {
      source: 'attachment'
      attachmentName: string
      onImport: (calendarId: string) => Promise<void>
    }
)

export function CalendarImportDialog(props: CalendarImportProps) {
  const { calendars, defaultCalendar, onSettled, onClose } = props
  const { t, formatError } = useI18n()
  const [calendarId, setCalendarId] = useState(defaultCalendar)
  const [file, setFile] = useState<File | null>(null)
  const [confirmed, setConfirmed] = useState(false)
  const [pending, setPending] = useState(false)
  const [attempted, setAttempted] = useState(false)
  const [complete, setComplete] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const submitting = useRef(false)
  const writable = calendars.filter(
    (calendar) => calendar.myRights.mayWriteAll || calendar.myRights.mayWriteOwn,
  )
  const validDestination = writable.some((calendar) => calendar.id === calendarId)
  const ready = validDestination && (props.source === 'attachment' || file !== null)

  async function submit() {
    if (submitting.current || attempted || !confirmed || !ready) return
    if (props.source === 'file' && file && file.size > 1024 * 1024) {
      setError(t('calendar.importFileTooLarge'))
      return
    }
    const target = calendarId
    submitting.current = true
    setPending(true)
    setError(null)
    let dispatched = false
    try {
      if (props.source === 'file' && file) {
        const bytes = await file.arrayBuffer()
        let content: string
        try {
          content = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
        } catch {
          setError(t('calendar.importFileInvalid'))
          return
        }
        setAttempted(true)
        dispatched = true
        await props.onImport(target, content)
      } else if (props.source === 'attachment') {
        setAttempted(true)
        dispatched = true
        await props.onImport(target)
      }
      setComplete(true)
    } catch (cause) {
      setError(formatError(cause))
    } finally {
      if (dispatched) onSettled()
      submitting.current = false
      setPending(false)
    }
  }

  function close() {
    if (!submitting.current) onClose()
  }

  return (
    <Dialog open onOpenChange={(open) => !open && close()}>
      <DialogContent showCloseButton={false} className="max-h-[calc(100dvh-2rem)] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>
            {t(props.source === 'file' ? 'calendar.import' : 'calendar.importInvitation')}
          </DialogTitle>
          <DialogDescription>
            {t(props.source === 'file' ? 'calendar.importHint' : 'calendar.invitationImportHint')}
          </DialogDescription>
        </DialogHeader>
        <form
          className="grid min-w-0 gap-4"
          onSubmit={(event) => {
            event.preventDefault()
            void submit()
          }}
        >
          <div className="grid min-w-0 gap-2">
            <Label htmlFor="calendar-import-destination">{t('calendar.importDestination')}</Label>
            <select
              id="calendar-import-destination"
              className="h-9 w-full min-w-0 rounded-md border bg-background px-2"
              value={calendarId}
              disabled={pending || attempted}
              onChange={(event) => {
                setCalendarId(event.target.value)
                setConfirmed(false)
              }}
            >
              <option value="">{t('calendar.importNeedsCalendar')}</option>
              {writable.map((calendar) => (
                <option key={calendar.id} value={calendar.id}>
                  {calendar.name}
                </option>
              ))}
            </select>
            {props.source === 'file' ? (
              <>
                <Label htmlFor="calendar-import-file">{t('calendar.importFile')}</Label>
                <Input
                  id="calendar-import-file"
                  type="file"
                  accept=".ics,text/calendar"
                  disabled={pending || attempted}
                  onChange={(event) => {
                    setFile(event.target.files?.[0] ?? null)
                    setConfirmed(false)
                    setError(null)
                  }}
                />
              </>
            ) : (
              <p className="break-words text-sm">{props.attachmentName}</p>
            )}
          </div>
          <div className="flex items-start gap-2">
            <Checkbox
              id="calendar-import-confirm"
              checked={confirmed}
              disabled={pending || attempted || !ready}
              onCheckedChange={(checked) => setConfirmed(checked === true)}
            />
            <Label htmlFor="calendar-import-confirm">
              {t(
                props.source === 'file'
                  ? 'calendar.importConfirm'
                  : 'calendar.invitationImportConfirm',
              )}
            </Label>
          </div>
          {error ? (
            <p role="alert" className="text-sm text-destructive">
              {error}
            </p>
          ) : null}
          {complete ? (
            <p role="status" className="text-sm">
              {t('calendar.importComplete')}
            </p>
          ) : null}
          {attempted ? (
            <p className="text-sm text-muted-foreground">{t('calendar.importNoReplay')}</p>
          ) : null}
          <DialogFooter>
            <Button type="button" variant="outline" disabled={pending} onClick={close}>
              {t('common.close')}
            </Button>
            <Button type="submit" disabled={pending || attempted || !ready || !confirmed}>
              {t(pending ? 'common.saving' : 'calendar.import')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
