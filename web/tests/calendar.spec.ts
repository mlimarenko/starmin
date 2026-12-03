import { randomUUID } from 'node:crypto'
import { test, expect, nativeContext, sdk } from './native-context'
import type { EventWrite } from '../src/api/user-generated/types.gen'

test('calendar editor actions stay visible when the form scrolls', async ({ page, session }) => {
  await page.goto('/calendar')
  await page.locator('#calendar-date').fill(nativeContext().seedDate)
  const open = page.getByRole('button', { name: 'New event', exact: true })
  const editor = page.getByRole('dialog', { name: 'New event' })
  const title = editor.getByRole('textbox', { name: 'Title', exact: true })
  const cancel = editor.getByRole('button', { name: 'Cancel', exact: true })
  const save = editor.getByRole('button', { name: 'Save', exact: true })
  const recurrence = editor.getByRole('combobox', { name: 'Recurrence' })
  const reminder = editor.getByRole('combobox', { name: 'Reminder' })
  const choices = page.getByRole('listbox')

  await open.click()
  await expect(title).toBeFocused()
  await recurrence.press('Enter')
  await expect(choices.getByRole('option', { name: 'Daily', exact: true })).toBeVisible()
  await expect(choices.getByRole('option', { name: 'Keep current setting' })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(choices).toBeHidden()
  await expect(editor).toBeVisible()
  await expect(recurrence).toBeFocused()
  await recurrence.press('Enter')
  await choices.getByRole('option', { name: 'Daily', exact: true }).click()
  await expect(recurrence).toHaveText('Daily')
  await expect(cancel).toBeInViewport({ ratio: 1 })
  await expect(save).toBeInViewport({ ratio: 1 })

  const attendees = editor.getByRole('textbox', { name: 'Attendee email addresses' })
  await attendees.focus()
  await expect(attendees).toBeInViewport({ ratio: 1 })
  if (page.viewportSize()!.width < 640) {
    const scrollTop = await editor.locator('form').evaluate((form) => form.scrollTop)
    expect(scrollTop).toBeGreaterThan(0)
  }
  await page.keyboard.press('Tab')
  await expect(cancel).toBeFocused()
  await expect(save).toBeInViewport({ ratio: 1 })
  await page.keyboard.press('Enter')
  await expect(editor).toBeHidden()

  await open.click()
  await title.fill(`Acceptance ${randomUUID()}`)
  await reminder.press('Enter')
  await expect(choices.getByRole('option', { name: 'Keep current setting' })).toHaveCount(0)
  await choices.getByRole('option', { name: '15 minutes before', exact: true }).click()
  await expect(reminder).toHaveText('15 minutes before')
  const created = page.waitForResponse(
    (response) =>
      response.request().method() === 'POST' &&
      new URL(response.url()).pathname === '/api/v1/calendar/events',
  )
  await title.press('Enter')
  const response = await created
  expect(response.status()).toBe(201)
  const event = (await response.json()) as { id: string }
  try {
    await expect(editor).toBeHidden()
    expect(response.request().postDataJSON()).toMatchObject({ alert_minutes: 15 })
  } finally {
    await sdk.deleteCalendarEvent({ client: session.client, path: { id: event.id } })
  }
})

test('native calendar and event CRUD render the actual seed date on each viewport', async ({
  page,
  session,
}) => {
  const seeded = await sdk.getCalendarEvent({
    client: session.client,
    path: { id: session.user.eventId },
  })
  expect(seeded.response?.status).toBe(200)
  await page.goto('/calendar')
  await page.locator('#calendar-date').fill(seeded.data!.start.slice(0, 10))
  await expect(
    page.getByRole('heading', { name: seeded.data!.title!, exact: true }).first(),
  ).toBeVisible()
  if (page.viewportSize()!.width < 640) {
    await expect(page.getByRole('button', { name: 'Agenda', exact: true })).toHaveAttribute(
      'aria-pressed',
      'true',
    )
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth > window.innerWidth,
    )
    expect(overflow, 'mobile agenda must not require horizontal scrolling').toBe(false)
  }
  await page.keyboard.press('Tab')
  expect(await page.evaluate(() => document.activeElement !== document.body)).toBe(true)
  await page.screenshot({
    path: test.info().outputPath('authenticated-calendar.png'),
    fullPage: true,
  })

  const name = `Acceptance ${randomUUID()}`
  const calendar = await sdk.createCalendar({
    client: session.client,
    body: { name, color: '#2563eb', time_zone: 'UTC' },
  })
  expect(calendar.response?.status).toBe(201)
  const id = calendar.data!.id
  let eventId: string | undefined
  try {
    expect(
      (
        await sdk.updateCalendar({
          client: session.client,
          path: { id },
          body: { name: `${name} renamed`, color: '#16a34a', time_zone: 'UTC' },
        })
      ).response?.ok,
    ).toBe(true)
    const calendars = await sdk.listCalendars({ client: session.client })
    expect(calendars.data?.find((calendar) => calendar.id === id)?.name).toBe(`${name} renamed`)
    expect(calendars.data?.find((calendar) => calendar.id === id)?.timeZone).toBe('Etc/UTC')
    const body: EventWrite = {
      calendar_id: id,
      title: name,
      description: 'Isolated native event',
      start: `${nativeContext().seedDate}T12:00:00`,
      time_zone: 'UTC',
      duration_minutes: 30,
      all_day: false,
      recurrence: null,
      clear_recurrence: true,
      alert_minutes: 0,
    }
    const invalid = await sdk.createCalendarEvent({
      client: session.client,
      body: { ...body, time_zone: 'Not/AZone' },
    })
    expect(invalid.response?.status).toBe(400)
    expect(invalid.error).toMatchObject({ code: 'calendar.invalid' })
    const empty = await sdk.listCalendarEvents({
      client: session.client,
      query: {
        calendar_id: id,
        time_zone: 'UTC',
        after: `${nativeContext().seedDate}T00:00:00`,
        before: `${nativeContext().seedDate}T23:59:59`,
      },
    })
    expect(empty.response?.status).toBe(200)
    expect(empty.data).toEqual([])
    const event = await sdk.createCalendarEvent({ client: session.client, body })
    expect(event.response?.status).toBe(201)
    eventId = event.data!.id
    const utc = await sdk.getCalendarEvent({ client: session.client, path: { id: eventId } })
    expect(utc.data?.timeZone).toBe('Etc/UTC')
    const invalidUpdate = await sdk.updateCalendarEvent({
      client: session.client,
      path: { id: eventId },
      body: { ...body, time_zone: 'Not/AZone' },
    })
    expect(invalidUpdate.response?.status).toBe(400)
    expect(invalidUpdate.error).toMatchObject({ code: 'calendar.invalid' })
    expect(
      (await sdk.getCalendarEvent({ client: session.client, path: { id: eventId } })).data,
    ).toEqual(utc.data)
    expect(
      (
        await sdk.updateCalendarEvent({
          client: session.client,
          path: { id: eventId },
          body: { ...body, title: `${name} edited`, time_zone: 'Europe/Moscow' },
        })
      ).response?.ok,
    ).toBe(true)
    const read = await sdk.getCalendarEvent({ client: session.client, path: { id: eventId } })
    expect(read.data?.title).toBe(`${name} edited`)
    expect(read.data?.timeZone).toBe('Europe/Moscow')
    expect(read.data?.start).toBe(body.start)
    expect(read.data?.calendarIds[id]).toBe(true)
    expect(
      (await sdk.deleteCalendarEvent({ client: session.client, path: { id: eventId } })).response
        ?.ok,
    ).toBe(true)
    expect(
      (await sdk.getCalendarEvent({ client: session.client, path: { id: eventId } })).response
        ?.status,
    ).toBe(404)
    eventId = undefined
  } finally {
    if (eventId) await sdk.deleteCalendarEvent({ client: session.client, path: { id: eventId } })
    expect((await sdk.deleteCalendar({ client: session.client, path: { id } })).response?.ok).toBe(
      true,
    )
  }
})
