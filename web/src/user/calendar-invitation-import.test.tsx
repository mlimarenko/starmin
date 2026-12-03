// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { CalendarInvitationImport } from './calendar-invitation-import'
import type { Calendar } from './calendar-api'

const api = vi.hoisted(() => ({
  listCalendars: vi.fn(),
  importInvitation: vi.fn(),
}))
vi.mock('./calendar-api', () => api)
vi.mock('@/i18n/provider', () => ({
  useI18n: () => ({ lang: 'en', t: (key: string) => key, formatError: () => 'safe-error' }),
}))
const toast = vi.hoisted(() => ({ info: vi.fn() }))
vi.mock('sonner', () => ({ toast }))

const writableDefault: Calendar = {
  id: 'personal',
  name: 'Personal',
  isDefault: true,
  myRights: {
    mayReadItems: true,
    mayWriteAll: true,
    mayWriteOwn: true,
    mayDelete: true,
    mayRSVP: true,
  },
}
const readOnly: Calendar = {
  id: 'team',
  name: 'Team',
  isDefault: false,
  myRights: {
    mayReadItems: true,
    mayWriteAll: false,
    mayWriteOwn: false,
    mayDelete: false,
    mayRSVP: false,
  },
}
const writableShared: Calendar = {
  id: 'shared',
  name: 'Shared',
  isDefault: false,
  myRights: {
    mayReadItems: true,
    mayWriteAll: false,
    mayWriteOwn: true,
    mayDelete: false,
    mayRSVP: true,
  },
}
const calendars = [writableDefault, readOnly, writableShared]

let root: Root | undefined
let client: QueryClient | undefined

async function mount() {
  const container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  await act(async () =>
    root!.render(
      <QueryClientProvider client={client!}>
        <CalendarInvitationImport messageId="msg-1" blobId="blob-1" name="invite.ics" />
      </QueryClientProvider>,
    ),
  )
  // Query notifications are asynchronous; one bounded advance is not a readiness loop.
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1)
  })
  return container
}

function trigger() {
  return [...document.querySelectorAll('button')].find(
    (button) =>
      button.textContent === 'calendar.importInvitation' || button.textContent === 'common.loading',
  )!
}
function submit() {
  return document.querySelector<HTMLButtonElement>('form button[type="submit"]')!
}
async function open() {
  await act(async () => {
    trigger().click()
    await vi.advanceTimersByTimeAsync(2)
  })
}

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn()
      unobserve = vi.fn()
      disconnect = vi.fn()
    },
  )
  api.listCalendars.mockReset()
  api.importInvitation.mockReset()
  toast.info.mockReset()
  api.listCalendars.mockResolvedValue(calendars)
  api.importInvitation.mockResolvedValue({
    id: 'event-1',
    uid: 'event-1@example.org',
    outcome: 'created',
  })
})
afterEach(async () => {
  if (root) await act(async () => root!.unmount())
  root = undefined
  client?.clear()
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('CalendarInvitationImport', () => {
  it('reads the calendars lazily, only after the invitation is opened', async () => {
    const container = await mount()
    expect(api.listCalendars).not.toHaveBeenCalled()
    expect(api.importInvitation).not.toHaveBeenCalled()
    expect(trigger().disabled).toBe(false)
    await open()
    expect(api.listCalendars).toHaveBeenCalledTimes(1)
    expect(container.querySelector('input[type="file"]')).toBeNull()
    expect(document.querySelector('input[type="file"]')).toBeNull()
  })

  it('offers only writable calendars and binds the owned message and attachment', async () => {
    await mount()
    await open()
    const select = document.querySelector<HTMLSelectElement>('#calendar-import-destination')!
    expect([...select.options].map((option) => option.value)).toEqual(['', 'personal', 'shared'])
    expect(select.value).toBe('personal')
    await act(async () =>
      document.querySelector<HTMLButtonElement>('#calendar-import-confirm')!.click(),
    )
    const invalidate = vi.spyOn(client!, 'invalidateQueries')
    await act(async () => {
      submit().click()
      await vi.advanceTimersByTimeAsync(2)
    })
    expect(api.importInvitation).toHaveBeenCalledExactlyOnceWith('personal', 'msg-1', 'blob-1')
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['mail-user', 'calendar'] })
    expect(document.querySelector('[role="status"]')?.textContent).toBe('calendar.importComplete')
  })

  it('reports an already imported invitation without replaying the native write', async () => {
    api.importInvitation.mockResolvedValue({
      id: 'event-1',
      uid: 'event-1@example.org',
      outcome: 'alreadyImported',
    })
    await mount()
    await open()
    await act(async () =>
      document.querySelector<HTMLButtonElement>('#calendar-import-confirm')!.click(),
    )
    await act(async () => {
      submit().click()
      await vi.advanceTimersByTimeAsync(2)
    })
    expect(api.importInvitation).toHaveBeenCalledTimes(1)
    expect(toast.info).toHaveBeenCalledWith('calendar.alreadyImported')
    await act(async () => {
      submit().click()
      await vi.advanceTimersByTimeAsync(2)
    })
    expect(api.importInvitation).toHaveBeenCalledTimes(1)
    expect(submit().disabled).toBe(true)
  })

  it('surfaces a failed calendar read without importing and retries the read only', async () => {
    api.listCalendars.mockRejectedValue(new Error('private upstream detail'))
    const container = await mount()
    await open()
    expect(container.querySelector('[role="alert"]')?.textContent).toContain('safe-error')
    expect(document.body.textContent).not.toContain('private upstream detail')
    expect(api.importInvitation).not.toHaveBeenCalled()
    api.listCalendars.mockResolvedValue([writableDefault])
    await act(async () => {
      ;[...container.querySelectorAll('button')]
        .find((button) => button.textContent === 'common.retry')!
        .click()
      await vi.advanceTimersByTimeAsync(2)
    })
    expect(api.listCalendars).toHaveBeenCalledTimes(2)
    expect(api.importInvitation).not.toHaveBeenCalled()
    expect(document.querySelector('#calendar-import-destination')).not.toBeNull()
  })
})
