import { useState } from 'react'
import { Button } from '@/components/ui/button'
import { useI18n } from '@/i18n/provider'
import { respondToEvent, type CalendarEvent } from './calendar-api'

interface Props {
  event: CalendarEvent
  onResponded: () => void
}

/** Native persisted attendee events only; mail parts are never blindly imported or sent. */
export function InviteActions({ event, onResponded }: Props) {
  const { t, formatError } = useI18n()
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  if (event.isOrigin) return null

  async function reply(status: 'accepted' | 'declined' | 'tentative') {
    setPending(true)
    setError(null)
    try {
      await respondToEvent(event.baseEventId ?? event.id, { status })
      onResponded()
    } catch (cause) {
      setError(formatError(cause))
    } finally {
      setPending(false)
    }
  }

  return (
    <div className="grid gap-2">
      <div className="flex flex-wrap gap-2" aria-label={t('calendar.rsvp')}>
        {(['accepted', 'tentative', 'declined'] as const).map((status) => (
          <Button
            key={status}
            size="sm"
            variant="outline"
            disabled={pending}
            onClick={() => void reply(status)}
          >
            {t(`calendar.${status}`)}
          </Button>
        ))}
      </div>
      {error ? (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      ) : null}
    </div>
  )
}
