import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'

import { Button } from '@/components/ui/button'
import { ErrorState } from '@/components/data-state'
import { useI18n } from '@/i18n/provider'
import { importInvitation, listCalendars } from './calendar-api'
import { CalendarImportDialog } from './calendar-import'

/** The owned message and attachment, never a browser-supplied native DAV href. */
export function CalendarInvitationImport({
  messageId,
  blobId,
  name,
}: {
  messageId: string
  blobId: string
  name: string
}) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const client = useQueryClient()
  const calendars = useQuery({
    queryKey: ['mail-user', 'calendar', 'calendars'],
    queryFn: listCalendars,
    enabled: open,
  })
  const writable =
    calendars.data?.filter(
      (calendar) => calendar.myRights.mayWriteAll || calendar.myRights.mayWriteOwn,
    ) ?? []
  const defaultCalendar = writable.find((calendar) => calendar.isDefault) ?? writable[0]
  return (
    <>
      <Button size="sm" variant="outline" onClick={() => setOpen(true)} disabled={open}>
        {t(open && calendars.isPending ? 'common.loading' : 'calendar.importInvitation')}
      </Button>
      {open && !calendars.isSuccess ? (
        <Button size="sm" variant="outline" onClick={() => setOpen(false)}>
          {t('common.close')}
        </Button>
      ) : null}
      {open && calendars.isError ? (
        <ErrorState
          error={calendars.error}
          onRetry={() => {
            void calendars.refetch({ cancelRefetch: false })
          }}
        />
      ) : null}
      {open && calendars.isSuccess ? (
        <CalendarImportDialog
          source="attachment"
          attachmentName={name}
          calendars={calendars.data}
          defaultCalendar={defaultCalendar?.id ?? ''}
          onClose={() => setOpen(false)}
          onSettled={() => {
            void client.invalidateQueries({ queryKey: ['mail-user', 'calendar'] })
          }}
          onImport={async (calendarId) => {
            const result = await importInvitation(calendarId, messageId, blobId)
            if (result.outcome === 'alreadyImported') toast.info(t('calendar.alreadyImported'))
          }}
        />
      ) : null}
    </>
  )
}
