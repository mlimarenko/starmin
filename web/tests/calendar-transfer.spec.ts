import { randomUUID } from 'node:crypto'

import { expect, nativeContext, sdk, test } from './native-context'
import type { CalendarImportResult } from '../src/api/user-generated/types.gen'

const EVENT_TIME_ZONE = 'America/New_York'

/** One ordinary iCalendar series: named timezone, three weekly occurrences, no iTIP METHOD. */
function eventIcs(options: { uid: string; title: string; date: string }): string {
  const compact = options.date.replaceAll('-', '')
  return [
    'BEGIN:VCALENDAR',
    'VERSION:2.0',
    'PRODID:-//Starmin//Calendar transfer acceptance 1.0//EN',
    'BEGIN:VEVENT',
    `UID:${options.uid}`,
    'SEQUENCE:0',
    'DTSTAMP:20260101T000000Z',
    `DTSTART;TZID=${EVENT_TIME_ZONE}:${compact}T090000`,
    `DTEND;TZID=${EVENT_TIME_ZONE}:${compact}T100000`,
    `SUMMARY:${options.title}`,
    'RRULE:FREQ=WEEKLY;COUNT=3',
    'END:VEVENT',
    'END:VCALENDAR',
    '',
  ].join('\r\n')
}

test('the rendered import stores one native series that exports and re-imports without a second write', async ({
  page,
  session,
}) => {
  const calendarId = session.user.calendarId
  const uid = `${randomUUID()}@example.org`
  // Wide glyphs and an unbroken word expose intrinsic track growth reliably.
  const title = `Transfer series 88888888-8888-4888-8888-888888888888 ОченьДлинноеНепрерывноеНазваниеКалендарногоСобытия ${randomUUID()}`
  const date = nativeContext().seedDate
  const data = eventIcs({ uid, title, date })
  let eventId: string | undefined
  try {
    await page.goto('/calendar')
    await page.locator('#calendar-date').fill(date)
    await page.getByRole('button', { name: 'Import .ics', exact: true }).click()
    const dialog = page.getByRole('dialog')
    await expect(dialog).toBeVisible()
    // The dialog defaults to the signed-in user's own writable default calendar.
    await expect(dialog.locator('#calendar-import-destination')).toHaveValue(calendarId)
    await dialog.locator('#calendar-import-file').setInputFiles({
      name: 'series.ics',
      mimeType: 'text/calendar',
      buffer: Buffer.from(data),
    })
    await dialog.locator('#calendar-import-confirm').click()
    await page.setViewportSize({ width: 1440, height: 1000 })
    await page.screenshot({
      path: test.info().outputPath('calendar-import-desktop.png'),
      fullPage: true,
    })
    await page.setViewportSize({ width: 390, height: 844 })
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
    await expect(dialog.locator('form button[type="submit"]')).toBeInViewport()
    await page.screenshot({
      path: test.info().outputPath('calendar-import-mobile.png'),
      fullPage: true,
    })
    const response = page.waitForResponse(
      (candidate) =>
        new URL(candidate.url()).pathname === '/api/v1/calendar/events/import' &&
        candidate.request().method() === 'POST',
    )
    await dialog.locator('form button[type="submit"]').click()
    const imported = await response
    expect(imported.status()).toBe(200)
    const result: CalendarImportResult = await imported.json()
    expect(result.outcome).toBe('created')
    expect(result.uid).toBe(uid)
    eventId = result.id
    await expect(dialog.getByRole('status')).toHaveText('Import completed.')
    await expect(dialog.locator('form button[type="submit"]')).toBeDisabled()
    await dialog.getByRole('button', { name: 'Close', exact: true }).click()

    const stored = await sdk.getCalendarEvent({ client: session.client, path: { id: eventId } })
    expect(stored.response?.status).toBe(200)
    expect(stored.data?.title).toBe(title)
    expect(stored.data?.calendarIds[calendarId]).toBe(true)
    const article = page
      .getByRole('article')
      .filter({ has: page.getByRole('heading', { name: title, exact: true }) })
      .first()
    const exportButton = article.getByRole('button', { name: 'Export .ics', exact: true })
    await expect(exportButton).toBeVisible()
    // Read both rectangles in the same layout frame, including the content edge.
    const contained = await exportButton.evaluate((button) => {
      const card = button.closest('article')!
      const cardBox = card.getBoundingClientRect()
      const buttonBox = button.getBoundingClientRect()
      const style = getComputedStyle(card)
      return (
        card.querySelector('h3')!.scrollWidth <= card.querySelector('h3')!.clientWidth &&
        buttonBox.right <= cardBox.right - parseFloat(style.paddingRight) &&
        buttonBox.left >=
          cardBox.left + parseFloat(style.paddingLeft) + parseFloat(style.borderLeftWidth)
      )
    })
    expect(contained, 'export remains inside the narrow card content, even with a wide title').toBe(
      true,
    )
    const download = page.waitForEvent('download', { timeout: 15_000 })
    await exportButton.click()
    expect((await download).suggestedFilename()).toBe('event.ics')
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
    await page.screenshot({
      path: test.info().outputPath('calendar-transfer-mobile.png'),
      fullPage: true,
    })

    // The native export carries the preserved identity, timezone and recurrence.
    const exported = await sdk.exportCalendarEvent({
      client: session.client,
      path: { id: eventId },
      parseAs: 'text',
    })
    expect(exported.response?.status).toBe(200)
    expect(exported.response?.headers.get('content-type')).toContain('text/calendar')
    // Content lines may be folded after 75 octets, including within long titles.
    const ics = String(exported.data).replace(/\r?\n[ \t]/g, '')
    expect(ics).toContain(`UID:${uid}`)
    expect(ics).toContain(`SUMMARY:${title}`)
    expect(ics).toContain(EVENT_TIME_ZONE)
    expect(ics).toMatch(/RRULE:.*FREQ=WEEKLY/)
    expect(ics).toMatch(/RRULE:.*COUNT=3/)

    // A second import resolves to the same native event and never writes again.
    const again = await sdk.importCalendarEvent({
      client: session.client,
      body: { calendar_id: calendarId, data, confirmed: true },
    })
    expect(again.response?.status).toBe(200)
    expect(again.data?.outcome).toBe('alreadyImported')
    expect(again.data?.id).toBe(eventId)
    expect(again.data?.uid).toBe(uid)
  } finally {
    if (eventId) await sdk.deleteCalendarEvent({ client: session.client, path: { id: eventId } })
  }
})

test('the rendered import rejects an iTIP request file and the API rejects unconfirmed or unknown destinations', async ({
  page,
  session,
}) => {
  const calendarId = session.user.calendarId
  const uid = `${randomUUID()}@example.org`
  const date = nativeContext().seedDate
  const data = eventIcs({ uid, title: `Rejected ${randomUUID()}`, date })
  const requestFile = data.replace('BEGIN:VCALENDAR\r\n', 'BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\n')

  await page.goto('/calendar')
  await page.getByRole('button', { name: 'Import .ics', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await dialog.locator('#calendar-import-file').setInputFiles({
    name: 'request.ics',
    mimeType: 'text/calendar',
    buffer: Buffer.from(requestFile),
  })
  await dialog.locator('#calendar-import-confirm').click()
  const rejected = page.waitForResponse(
    (candidate) =>
      new URL(candidate.url()).pathname === '/api/v1/calendar/events/import' &&
      candidate.request().method() === 'POST',
  )
  await dialog.locator('form button[type="submit"]').click()
  expect((await rejected).status()).toBe(400)
  await expect(dialog.getByRole('alert')).toBeVisible()
  await expect(dialog.getByRole('status')).toHaveCount(0)
  // An attempted request is not replayed from the dialog.
  await expect(dialog.locator('form button[type="submit"]')).toBeDisabled()

  const unconfirmed = await sdk.importCalendarEvent({
    client: session.client,
    body: { calendar_id: calendarId, data, confirmed: false },
  })
  expect(unconfirmed.response?.status).toBe(400)
  expect(unconfirmed.error).toMatchObject({ code: 'calendar.import_unconfirmed' })

  const malformed = await sdk.importCalendarEvent({
    client: session.client,
    body: { calendar_id: '', data, confirmed: true },
  })
  expect(malformed.response?.status).toBe(400)
  expect(malformed.error).toMatchObject({ code: 'calendar.invalid' })

  const foreign = await sdk.importCalendarEvent({
    client: session.client,
    body: { calendar_id: randomUUID(), data, confirmed: true },
  })
  expect(foreign.response?.status).toBe(404)
  expect(foreign.error).toMatchObject({ code: 'not_found' })
})

test('an owned mailbox invitation attachment reports an explicit idempotent outcome', async ({
  session,
}) => {
  const list = await sdk.userMailMessages({ client: session.client, query: { per_page: 50 } })
  expect(list.response?.status).toBe(200)
  let found: { messageId: string; blobId: string } | undefined
  for (const item of list.data?.items ?? []) {
    const full = await sdk.userMailMessage({ client: session.client, path: { id: item.id } })
    for (const part of full.data?.attachments ?? []) {
      if (part.type !== 'text/calendar') continue
      const attachment = await sdk.userMailPart({
        client: session.client,
        path: { id: item.id, blob: part.blob_id },
        parseAs: 'text',
      })
      expect(attachment.response?.status).toBe(200)
      const text = String(attachment.data).replace(/\r?\n[ \t]/g, '')
      // Native scheduling also delivered CANCEL messages; only REQUEST is importable.
      if (/^METHOD:REQUEST\r?$/im.test(text)) {
        found = { messageId: item.id, blobId: part.blob_id }
        break
      }
    }
    if (found) break
  }
  // No skip and no mock: the native fixture must deliver the scheduling request as owned mail.
  expect(found, 'the fixture must deliver a text/calendar invitation attachment').toBeDefined()

  const body = {
    calendar_id: session.user.calendarId,
    message_id: found!.messageId,
    blob_id: found!.blobId,
    confirmed: true,
  }
  const imported = await sdk.importCalendarInvitation({ client: session.client, body })
  expect(imported.error).toBeUndefined()
  expect(imported.response?.status).toBe(200)
  expect(['created', 'alreadyImported']).toContain(imported.data?.outcome)
  const repeated = await sdk.importCalendarInvitation({ client: session.client, body })
  expect(repeated.response?.status).toBe(200)
  expect(repeated.data?.outcome).toBe('alreadyImported')
  expect(repeated.data?.id).toBe(imported.data?.id)
  expect(repeated.data?.uid).toBe(imported.data?.uid)
  // Delete only an event this test itself created; the native working event stays.
  if (imported.data?.outcome === 'created')
    await sdk.deleteCalendarEvent({ client: session.client, path: { id: imported.data.id } })
})
