/** All account selectors and scheduling decisions remain behind the personal SDK. */
import { ApiError, unwrap } from '@/api/client'
import {
  listCalendars as sdkListCalendars,
  createCalendar as sdkCreateCalendar,
  updateCalendar as sdkUpdateCalendar,
  deleteCalendar as sdkDeleteCalendar,
  listCalendarEvents as sdkListCalendarEvents,
  getCalendarEvent as sdkGetCalendarEvent,
  createCalendarEvent as sdkCreateCalendarEvent,
  updateCalendarEvent as sdkUpdateCalendarEvent,
  deleteCalendarEvent as sdkDeleteCalendarEvent,
  respondToCalendarEvent as sdkRespondToCalendarEvent,
  exportCalendarEvent as sdkExportCalendarEvent,
  importCalendarEvent as sdkImportCalendarEvent,
  importCalendarInvitation as sdkImportCalendarInvitation,
} from '@/api/user-generated/sdk.gen'
import type {
  CalendarWrite,
  EventWrite,
  ListCalendarEventsData,
  RsvpWrite,
} from '@/api/user-generated/types.gen'

export type { Calendar, CalendarEvent, EventWrite } from '@/api/user-generated/types.gen'

export async function listCalendars() {
  return unwrap(await sdkListCalendars())
}
export async function createCalendar(body: CalendarWrite) {
  return unwrap(await sdkCreateCalendar({ body }))
}
export async function updateCalendar(id: string, body: CalendarWrite) {
  await unwrap(await sdkUpdateCalendar({ path: { id }, body }))
}
export async function deleteCalendar(id: string) {
  await unwrap(await sdkDeleteCalendar({ path: { id } }))
}
export async function listEvents(query: ListCalendarEventsData['query']) {
  return unwrap(await sdkListCalendarEvents({ query }))
}
export async function getEvent(id: string) {
  return unwrap(await sdkGetCalendarEvent({ path: { id } }))
}
export async function createEvent(body: EventWrite) {
  return unwrap(await sdkCreateCalendarEvent({ body }))
}
export async function updateEvent(id: string, body: EventWrite) {
  await unwrap(await sdkUpdateCalendarEvent({ path: { id }, body }))
}
export async function deleteEvent(id: string) {
  await unwrap(await sdkDeleteCalendarEvent({ path: { id } }))
}
export async function respondToEvent(id: string, body: RsvpWrite) {
  await unwrap(await sdkRespondToCalendarEvent({ path: { id }, body }))
}

export async function importEvent(calendarId: string, data: string) {
  return unwrap(
    await sdkImportCalendarEvent({ body: { calendar_id: calendarId, data, confirmed: true } }),
  )
}

export async function importInvitation(calendarId: string, messageId: string, blobId: string) {
  return unwrap(
    await sdkImportCalendarInvitation({
      body: { calendar_id: calendarId, message_id: messageId, blob_id: blobId, confirmed: true },
    }),
  )
}

export async function exportEvent(id: string, signal: AbortSignal): Promise<Blob> {
  const data: unknown = await unwrap(
    await sdkExportCalendarEvent({ path: { id }, parseAs: 'blob', signal }),
  )
  if (!(data instanceof Blob)) throw new ApiError(0, 'internal', 'Missing iCalendar response')
  return data
}
