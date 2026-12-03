// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { InviteActions } from './invites'
import type { CalendarEvent } from './calendar-api'

const api = vi.hoisted(() => ({ respondToEvent: vi.fn() }))
vi.mock('./calendar-api', () => api)
vi.mock('@/i18n/provider', () => ({
  useI18n: () => ({ t: (key: string) => key, formatError: () => 'safe-error' }),
}))
const event: CalendarEvent = {
  id: 'instance',
  baseEventId: 'base',
  title: 'Invitation',
  description: '',
  start: '2026-03-08T09:00:00',
  duration: 'PT1H',
  timeZone: 'America/New_York',
  showWithoutTime: false,
  isOrigin: false,
  utcStart: '2026-03-08T13:00:00Z',
  utcEnd: '2026-03-08T14:00:00Z',
  calendarIds: { a: true },
}
let root: Root | undefined
beforeEach(() => {
  api.respondToEvent.mockReset()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
})
afterEach(async () => {
  if (root) await act(async () => root!.unmount())
  root = undefined
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})
async function mount(isOrigin = false) {
  const container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  const onResponded = vi.fn()
  await act(async () =>
    root!.render(<InviteActions event={{ ...event, isOrigin }} onResponded={onResponded} />),
  )
  return { container, onResponded }
}
it('sends exactly one native RSVP with no organizer, participant or account input', async () => {
  api.respondToEvent.mockResolvedValue(undefined)
  const { container, onResponded } = await mount()
  await act(async () => container.querySelector('button')!.click())
  expect(api.respondToEvent).toHaveBeenCalledExactlyOnceWith('base', { status: 'accepted' })
  expect(onResponded).toHaveBeenCalledTimes(1)
})
it('does not retry ambiguous failure or show upstream contents', async () => {
  api.respondToEvent.mockRejectedValue(new Error('upstream calendar contents'))
  const { container, onResponded } = await mount()
  await act(async () => container.querySelector('button')!.click())
  expect(api.respondToEvent).toHaveBeenCalledTimes(1)
  expect(onResponded).not.toHaveBeenCalled()
  expect(container.querySelector('[role="alert"]')?.textContent).toBe('safe-error')
  expect(container.textContent).not.toContain('upstream calendar contents')
})
it('never offers RSVP on an organizer event', async () => {
  const { container } = await mount(true)
  expect(container.querySelector('button')).toBeNull()
  expect(api.respondToEvent).not.toHaveBeenCalled()
})
