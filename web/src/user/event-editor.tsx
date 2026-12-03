import { useId, useState } from 'react'
import { Button } from '@/components/ui/button'
import { NativeCheckbox } from '@/components/ui/checkbox'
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
import { NumberInput } from '@/components/ui/number-input'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { useI18n } from '@/i18n/provider'
import { createEvent, updateEvent, type CalendarEvent, type EventWrite } from './calendar-api'

interface Props {
  event: CalendarEvent | null
  calendarId: string
  date: string
  timeZone: string
  onClose: () => void
  onSaved: () => void
}

function durationMinutes(duration: string): number {
  const match = /^P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?$/.exec(duration)
  if (!match) throw new Error('calendar.invalid_duration')
  return (
    Number(match[1] ?? 0) * 10080 +
    Number(match[2] ?? 0) * 1440 +
    Number(match[3] ?? 0) * 60 +
    Number(match[4] ?? 0) +
    Number(match[5] ?? 0) / 60
  )
}

export function EventEditor({ event, calendarId, date, timeZone, onClose, onSaved }: Props) {
  const { t, formatError } = useI18n()
  const formId = useId()
  const [title, setTitle] = useState(event?.title ?? '')
  const [description, setDescription] = useState(event?.description ?? '')
  const [start, setStart] = useState(event?.start.slice(0, 16) ?? `${date}T09:00`)
  const [zone, setZone] = useState(event?.timeZone ?? timeZone)
  const [allDay, setAllDay] = useState(event?.showWithoutTime ?? false)
  const [duration, setDuration] = useState(() =>
    event ? durationMinutes(event.duration) / (event.showWithoutTime ? 1440 : 1) : 60,
  )
  // `preserve`/omission only means something when an existing series is edited; a new event has
  // no current setting to keep, so it starts at the explicit choices `none` and `0`.
  const [frequency, setFrequency] = useState(event ? 'preserve' : 'none')
  const [count, setCount] = useState(10)
  const [alert, setAlert] = useState(event ? 'preserve' : '0')
  const [attendees, setAttendees] = useState('')
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const durationLabel = t(allDay ? 'calendar.days' : 'calendar.minutes')
  const occurrencesLabel = t('calendar.occurrences')

  async function submit() {
    setPending(true)
    setError(null)
    const recurrenceFrequency =
      frequency === 'daily' ||
      frequency === 'weekly' ||
      frequency === 'monthly' ||
      frequency === 'yearly'
        ? frequency
        : null
    const body: EventWrite = {
      calendar_id: calendarId,
      title: title.trim(),
      description,
      start: allDay ? `${start.slice(0, 10)}T00:00:00` : `${start.slice(0, 16)}:00`,
      time_zone: zone,
      all_day: allDay,
      duration_minutes: allDay ? duration * 1440 : duration,
      recurrence: recurrenceFrequency
        ? { frequency: recurrenceFrequency, interval: 1, count }
        : null,
      clear_recurrence: frequency === 'none',
      alert_minutes: alert === 'preserve' ? null : Number(alert),
      attendees: event
        ? null
        : attendees
            .split(/[;,\n]/)
            .map((email) => email.trim())
            .filter(Boolean),
    }
    try {
      if (event) await updateEvent(event.id, body)
      else await createEvent(body)
      onSaved()
    } catch (cause) {
      setError(formatError(cause))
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
      <DialogContent className="flex max-h-[90dvh] flex-col overflow-hidden">
        <DialogHeader className="shrink-0">
          <DialogTitle>{t(event ? 'calendar.editEvent' : 'calendar.newEvent')}</DialogTitle>
          <DialogDescription>{t('calendar.nativeScheduling')}</DialogDescription>
        </DialogHeader>
        <form
          id={formId}
          className="-m-1 grid min-h-0 gap-4 overflow-y-auto overscroll-contain p-1"
          onSubmit={(e) => {
            e.preventDefault()
            if (!pending) void submit()
          }}
        >
          <div className="grid gap-2">
            <Label htmlFor="event-title">{t('calendar.eventTitle')}</Label>
            <Input
              id="event-title"
              autoFocus
              required
              maxLength={500}
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              disabled={pending}
            />
          </div>
          <div className="grid gap-2">
            <Label htmlFor="event-description">{t('calendar.description')}</Label>
            <Textarea
              id="event-description"
              maxLength={20000}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              disabled={pending}
            />
          </div>
          <label className="flex w-fit cursor-pointer items-center gap-2 max-md:min-h-11">
            <NativeCheckbox
              checked={allDay}
              disabled={pending}
              onChange={(e) => {
                setAllDay(e.target.checked)
                setDuration(
                  e.target.checked ? Math.max(1, Math.ceil(duration / 1440)) : duration * 1440,
                )
              }}
            />
            {t('calendar.allDay')}
          </label>
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div className="grid gap-2">
              <Label htmlFor="event-start">{t('calendar.start')}</Label>
              <Input
                id="event-start"
                type={allDay ? 'date' : 'datetime-local'}
                required
                value={allDay ? start.slice(0, 10) : start}
                disabled={pending}
                onChange={(e) => setStart(allDay ? `${e.target.value}T00:00` : e.target.value)}
              />
            </div>
            <div className="grid gap-2">
              <Label htmlFor="event-duration">{durationLabel}</Label>
              <NumberInput
                id="event-duration"
                label={durationLabel}
                required
                min={1}
                max={allDay ? 365 : 525600}
                value={duration}
                disabled={pending}
                onValueChange={setDuration}
              />
            </div>
          </div>
          <div className="grid gap-2">
            <Label htmlFor="event-zone">{t('calendar.timezone')}</Label>
            <Input
              id="event-zone"
              required
              maxLength={100}
              value={zone}
              disabled={pending}
              onChange={(e) => setZone(e.target.value)}
            />
          </div>
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div className="grid gap-2">
              <Label htmlFor="event-recurrence">{t('calendar.recurrence')}</Label>
              <Select value={frequency} onValueChange={setFrequency} disabled={pending}>
                <SelectTrigger id="event-recurrence" className="w-full min-w-0 max-sm:min-h-11">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {(event
                    ? ['preserve', 'none', 'daily', 'weekly', 'monthly', 'yearly']
                    : ['none', 'daily', 'weekly', 'monthly', 'yearly']
                  ).map((value) => (
                    <SelectItem key={value} value={value} className="max-sm:min-h-11">
                      {t(`calendar.${value}`)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
            {!['preserve', 'none'].includes(frequency) ? (
              <div className="grid gap-2">
                <Label htmlFor="event-count">{occurrencesLabel}</Label>
                <NumberInput
                  id="event-count"
                  label={occurrencesLabel}
                  min={1}
                  max={1000}
                  required
                  value={count}
                  disabled={pending}
                  onValueChange={setCount}
                />
              </div>
            ) : null}
          </div>
          <div className="grid gap-2">
            <Label htmlFor="event-alert">{t('calendar.alert')}</Label>
            <Select value={alert} onValueChange={setAlert} disabled={pending}>
              <SelectTrigger id="event-alert" className="w-full min-w-0 max-sm:min-h-11">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {(event
                  ? ['preserve', '0', '5', '15', '60', '1440']
                  : ['0', '5', '15', '60', '1440']
                ).map((value) => (
                  <SelectItem key={value} value={value} className="max-sm:min-h-11">
                    {value === 'preserve'
                      ? t('calendar.preserve')
                      : value === '0'
                        ? t('calendar.none')
                        : t('calendar.minutesBefore', { count: value })}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          {!event ? (
            <div className="grid gap-2">
              <Label htmlFor="event-attendees">{t('calendar.attendees')}</Label>
              <Textarea
                id="event-attendees"
                value={attendees}
                disabled={pending}
                onChange={(e) => setAttendees(e.target.value)}
              />
              <p className="text-sm text-muted-foreground">{t('calendar.attendeeHelp')}</p>
            </div>
          ) : (
            <p className="text-sm text-muted-foreground">{t('calendar.attendeesPreserved')}</p>
          )}
        </form>
        {error ? (
          <p role="alert" className="shrink-0 text-sm text-destructive">
            {error}
          </p>
        ) : null}
        <DialogFooter className="shrink-0 flex-row flex-wrap justify-end border-t pt-4 max-sm:[&_button]:min-h-11">
          <Button type="button" variant="outline" onClick={onClose} disabled={pending}>
            {t('common.cancel')}
          </Button>
          <Button type="submit" form={formId} disabled={pending}>
            {t(pending ? 'common.saving' : 'common.save')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
