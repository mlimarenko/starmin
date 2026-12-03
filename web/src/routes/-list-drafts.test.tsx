// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  defaultScheduler,
  notifyManager,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query'
import { createMemoryHistory, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'

import { ApiError } from '@/api/client'
import type { ListDetail } from '@/api/endpoints'
import { queryKeys } from '@/api/queries'
import { detectLanguage, formatError, LANGUAGE_STORAGE_KEY, translate } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const api = vi.hoisted(() => ({ updateList: vi.fn() }))
const toast = vi.hoisted(() => ({ success: vi.fn(), warning: vi.fn() }))
vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('sonner', () => ({ toast }))
vi.mock('@/api/endpoints', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/api/endpoints')>()),
  authMe: async () => ({ csrf_token: 'fixture', can_manage: true }),
  listAdmission: async () => ({
    policy: { mode: 'open', allow: [], deny: [] },
    revision: 'fixture-revision',
    configured: false,
    inherited_from: [],
  }),
  updateList: (...args: unknown[]) => api.updateList(...args),
}))

const list = {
  id: 'l1',
  email: 'list@example.org',
  description: '',
  domain: 'example.org',
  member_count: 1,
  aliases: ['old-alias@example.org'],
  members: [{ address: 'old@example.org', kind: 'external' }],
} satisfies ListDetail

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask)
  api.updateList.mockReset()
  toast.success.mockReset()
  toast.warning.mockReset()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.spyOn(window, 'scrollTo').mockImplementation(() => {})
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
})
afterEach(() => {
  notifyManager.setScheduler(defaultScheduler)
  document.body.innerHTML = ''
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

async function mount() {
  const client = new QueryClient({
    defaultOptions: { queries: { staleTime: Infinity, retry: false } },
  })
  client.setQueryData(queryKeys.list('l1'), list)
  // Keep invalidation from using a real API; success must publish its returned detail.
  vi.spyOn(client, 'invalidateQueries').mockResolvedValue()
  const router = createRouter({
    routeTree,
    history: createMemoryHistory({ initialEntries: ['/lists/l1'] }),
    context: { queryClient: client },
  })
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () => {
    await router.load()
    root.render(
      <QueryClientProvider client={client}>
        <I18nProvider>
          <RouterProvider router={router} />
        </I18nProvider>
      </QueryClientProvider>,
    )
  })
  await act(async () => {})
  return { container, client, root, router }
}

function field(container: HTMLElement, kind: 'members' | 'aliases') {
  return container.querySelector<HTMLInputElement | HTMLTextAreaElement>(
    kind === 'members' ? '#add-members' : 'input[type="email"]',
  )!
}
function action(container: HTMLElement, kind: 'members' | 'aliases') {
  const label = translate(
    detectLanguage(localStorage.getItem(LANGUAGE_STORAGE_KEY)),
    kind === 'members' ? 'lists.addMembers' : 'lists.addAlias',
  )
  return [...container.querySelectorAll('button')].find((b) => b.textContent?.trim() === label)!
}
async function enter(input: HTMLInputElement | HTMLTextAreaElement, value: string) {
  await act(async () => {
    const prototype =
      input instanceof HTMLTextAreaElement
        ? HTMLTextAreaElement.prototype
        : HTMLInputElement.prototype
    Object.getOwnPropertyDescriptor(prototype, 'value')!.set!.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('Mailing-list addition drafts', () => {
  it('keeps acknowledged native reload warnings visible after an alias update', async () => {
    api.updateList.mockResolvedValueOnce({
      ...list,
      aliases: [...list.aliases, 'added@example.org'],
      reload_warning_count: 2,
    })
    const view = await mount()
    try {
      await enter(field(view.container, 'aliases'), 'added@example.org')
      await act(async () => {
        action(view.container, 'aliases').click()
      })
      expect(toast.warning).toHaveBeenCalledExactlyOnceWith(
        translate('en', 'lists.admission.savedWarning', { count: 2 }),
      )
      expect(toast.success).not.toHaveBeenCalled()
      expect(view.container.querySelector('[role="status"]')?.textContent).toContain('2')
      expect(field(view.container, 'aliases').value).toBe('')
    } finally {
      await act(async () => {
        view.root.unmount()
      })
    }
  })
  it.each(['en', 'ru'] as const)(
    'shows a translated late failure after leaving and remounting the same list (%s)',
    async (language) => {
      localStorage.setItem(LANGUAGE_STORAGE_KEY, language)
      const error = new ApiError(503, 'stalwart.unavailable', 'Raw fixture error')
      let fail!: (error: ApiError) => void
      api.updateList.mockImplementationOnce(
        () =>
          new Promise<ListDetail>((_resolve, reject) => {
            fail = reject
          }),
      )
      const { container, client, root, router } = await mount()
      try {
        client.setQueryData(queryKeys.list('l2'), { ...list, id: 'l2', email: 'other@example.org' })
        await enter(field(container, 'members'), 'submitted@example.org')
        await act(async () => action(container, 'members').click())
        await act(async () => {
          await router.navigate({ to: '/lists/$id', params: { id: 'l2' } })
        })
        expect(container.querySelector('[role="alert"]')).toBeNull()
        await act(async () => {
          await router.navigate({ to: '/lists/$id', params: { id: 'l1' } })
        })
        await enter(field(container, 'members'), 'current@example.org')
        expect(action(container, 'members').disabled).toBe(true)
        await act(async () => fail(error))
        expect(container.querySelector('[role="alert"]')?.textContent).toBe(
          formatError(error, language),
        )
        expect(container.textContent).not.toContain(error.message)
        expect(field(container, 'members').value).toBe('current@example.org')
        expect(action(container, 'members').disabled).toBe(false)
        await enter(field(container, 'members'), 'editable@example.org')
        expect(field(container, 'members').value).toBe('editable@example.org')
      } finally {
        await act(async () => root.unmount())
        client.clear()
      }
    },
  )

  for (const operation of [
    'add member',
    'remove member',
    'add alias',
    'remove alias',
    'description',
  ] as const) {
    it(`retains ${operation} failure after settlement and remount, even when permissions change`, async () => {
      const error = new ApiError(503, 'stalwart.unavailable', 'Raw fixture error')
      api.updateList.mockRejectedValueOnce(error)
      const { container, client, root, router } = await mount()
      try {
        client.setQueryData(queryKeys.list('l2'), { ...list, id: 'l2', email: 'other@example.org' })
        if (operation === 'add member') await enter(field(container, 'members'), 'new@example.org')
        if (operation === 'add alias') await enter(field(container, 'aliases'), 'new@example.org')
        if (operation === 'description')
          await enter(
            container.querySelector<HTMLTextAreaElement>('#list-description')!,
            'Updated description',
          )
        await act(async () => {
          if (operation === 'add member') action(container, 'members').click()
          else if (operation === 'add alias') action(container, 'aliases').click()
          else if (operation === 'remove member')
            container
              .querySelector<HTMLButtonElement>('[aria-label="Remove old@example.org"]')!
              .click()
          else if (operation === 'remove alias')
            container
              .querySelector<HTMLButtonElement>('[aria-label="Delete old-alias@example.org"]')!
              .click()
          else
            [...container.querySelectorAll('button')]
              .find((button) => button.textContent?.trim() === 'Save')!
              .click()
        })
        expect(api.updateList).toHaveBeenCalledTimes(1)
        await act(async () => {
          await router.navigate({ to: '/lists/$id', params: { id: 'l2' } })
        })
        expect(container.querySelector('[role="alert"]')).toBeNull()
        await act(async () => client.setQueryData(queryKeys.me, { can_manage: false }))
        await act(async () => {
          await router.navigate({ to: '/lists/$id', params: { id: 'l1' } })
        })
        expect(container.querySelector('[role="alert"]')?.textContent).toBe(
          formatError(error, 'en'),
        )
        expect(container.textContent).not.toContain(error.message)
        await act(async () => {
          container
            .querySelector('form')!
            .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
        })
        expect(api.updateList).toHaveBeenCalledTimes(1)
      } finally {
        await act(async () => root.unmount())
        client.clear()
      }
    })
  }

  it('isolates list feedback and clears an earlier failure when a newer operation starts and succeeds', async () => {
    const error = new ApiError(503, 'stalwart.unavailable', 'Raw fixture error')
    let finish!: (value: ListDetail) => void
    api.updateList.mockResolvedValueOnce(list).mockRejectedValueOnce(error)
    const { container, client, root, router } = await mount()
    try {
      client.setQueryData(queryKeys.list('l2'), { ...list, id: 'l2', email: 'other@example.org' })
      // Equal submission timestamps must not determine which operation owns feedback.
      vi.spyOn(Date, 'now').mockReturnValue(Date.now())
      await enter(field(container, 'members'), 'first@example.org')
      await act(async () => action(container, 'members').click())
      await enter(field(container, 'members'), 'failed@example.org')
      await act(async () => action(container, 'members').click())
      expect(container.querySelector('[role="alert"]')?.textContent).toBe(formatError(error, 'en'))
      await act(async () => {
        await router.navigate({ to: '/lists/$id', params: { id: 'l2' } })
      })
      expect(container.querySelector('[role="alert"]')).toBeNull()
      api.updateList.mockResolvedValueOnce({ ...list, id: 'l2', email: 'other@example.org' })
      await enter(field(container, 'members'), 'other@example.org')
      await act(async () => action(container, 'members').click())
      await act(async () => {
        await router.navigate({ to: '/lists/$id', params: { id: 'l1' } })
      })
      expect(container.querySelector('[role="alert"]')?.textContent).toBe(formatError(error, 'en'))
      api.updateList.mockImplementationOnce(
        () =>
          new Promise<ListDetail>((resolve) => {
            finish = resolve
          }),
      )
      await enter(field(container, 'aliases'), 'retry@example.org')
      await act(async () => action(container, 'aliases').click())
      expect(container.querySelector('[role="alert"]')).toBeNull()
      expect(action(container, 'aliases').disabled).toBe(true)
      await act(async () => finish(list))
      expect(container.querySelector('[role="alert"]')).toBeNull()
      await act(async () => {
        await router.navigate({ to: '/lists/$id', params: { id: 'l2' } })
      })
      await act(async () => {
        await router.navigate({ to: '/lists/$id', params: { id: 'l1' } })
      })
      expect(container.querySelector('[role="alert"]')).toBeNull()
      expect(api.updateList).toHaveBeenCalledTimes(4)
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  for (const kind of ['members', 'aliases'] as const) {
    it(`preserves ${kind} after failure and clears only after successful retry`, async () => {
      const error = new ApiError(503, 'stalwart.unavailable', 'Raw fixture error')
      api.updateList.mockRejectedValueOnce(error).mockResolvedValueOnce({
        ...list,
        [kind]:
          kind === 'members'
            ? [...list.members, { address: 'new@example.org', kind: 'external' }]
            : [...list.aliases, 'new@example.org'],
      })
      const { container, client, root } = await mount()
      try {
        const input = field(container, kind)
        await enter(input, 'new@example.org')
        await act(async () => action(container, kind).click())
        expect(input.value).toBe('new@example.org')
        expect(container.querySelector('[role="alert"]')?.textContent).toBe(
          formatError(error, 'en'),
        )
        await act(async () => action(container, kind).click())
        expect(api.updateList).toHaveBeenCalledTimes(2)
        expect(api.updateList.mock.calls[0]).toEqual(api.updateList.mock.calls[1])
        expect(input.value).toBe('')
      } finally {
        await act(async () => root.unmount())
        client.clear()
      }
    })

    it(`keeps edits made to ${kind} while a request is pending`, async () => {
      let finish!: (value: ListDetail) => void
      api.updateList.mockImplementation(
        () =>
          new Promise<ListDetail>((resolve) => {
            finish = resolve
          }),
      )
      const { container, client, root } = await mount()
      try {
        const input = field(container, kind)
        await enter(input, 'submitted@example.org')
        await act(async () => action(container, kind).click())
        await enter(input, 'next@example.org')
        await act(async () => finish(list))
        expect(input.value).toBe('next@example.org')
      } finally {
        await act(async () => root.unmount())
        client.clear()
      }
    })
  }

  it('serializes all detail patches, including same-frame submissions and neighbour actions', async () => {
    let finish!: (value: ListDetail) => void
    api.updateList.mockImplementation(
      () =>
        new Promise<ListDetail>((resolve) => {
          finish = resolve
        }),
    )
    const { container, client, root } = await mount()
    try {
      await enter(field(container, 'members'), 'member@example.org')
      await enter(field(container, 'aliases'), 'alias@example.org')
      await act(async () => {
        action(container, 'aliases').click()
        container
          .querySelector('form')!
          .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
        action(container, 'members').click()
        ;[...container.querySelectorAll('button')]
          .find((button) => button.textContent?.trim() === 'Save')!
          .click()
        container
          .querySelector<HTMLButtonElement>('[aria-label="Delete old-alias@example.org"]')!
          .click()
        container.querySelector<HTMLButtonElement>('[aria-label="Remove old@example.org"]')!.click()
      })
      expect(api.updateList).toHaveBeenCalledTimes(1)
      expect(action(container, 'aliases').disabled).toBe(true)
      expect(action(container, 'members').disabled).toBe(true)
      expect(
        container.querySelector<HTMLButtonElement>('[aria-label="Delete old-alias@example.org"]')!
          .disabled,
      ).toBe(true)
      await act(async () => finish(list))
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('adds only the new members so an older member set cannot remove anyone', async () => {
    const fresh = {
      ...list,
      members: [...list.members, { address: 'first@example.org', kind: 'external' as const }],
    }
    api.updateList.mockResolvedValue(fresh)
    const { container, client, root } = await mount()
    try {
      await enter(field(container, 'members'), 'first@example.org')
      await act(async () => action(container, 'members').click())
      await enter(field(container, 'members'), 'second@example.org')
      await act(async () => action(container, 'members').click())
      expect(api.updateList.mock.calls[0][1]).toEqual({ add_members: ['first@example.org'] })
      expect(api.updateList.mock.calls[1][1]).toEqual({ add_members: ['second@example.org'] })
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('does not submit a draft when list management is read-only', async () => {
    const { container, client, root } = await mount()
    try {
      await act(async () => client.setQueryData(queryKeys.me, { can_manage: false }))
      await enter(field(container, 'aliases'), 'new@example.org')
      await act(async () => {
        container
          .querySelector('form')!
          .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
        action(container, 'members').click()
      })
      expect(api.updateList).not.toHaveBeenCalled()
      expect(field(container, 'aliases').value).toBe('new@example.org')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('does not clear a different list draft when an earlier request resolves', async () => {
    let finish!: (value: ListDetail) => void
    api.updateList.mockImplementation(
      () =>
        new Promise<ListDetail>((resolve) => {
          finish = resolve
        }),
    )
    const { container, client, root, router } = await mount()
    try {
      client.setQueryData(queryKeys.list('l2'), { ...list, id: 'l2', email: 'other@example.org' })
      await enter(field(container, 'members'), 'first@example.org')
      await act(async () => action(container, 'members').click())
      await act(async () => {
        await router.navigate({ to: '/lists/$id', params: { id: 'l2' } })
      })
      expect(field(container, 'members').value).toBe('')
      await enter(field(container, 'members'), 'other-draft@example.org')
      await act(async () => finish(list))
      expect(field(container, 'members').value).toBe('other-draft@example.org')
      expect(container.querySelector('h1')?.textContent).toBe('other@example.org')
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })

  it('keeps the same list locked across a route remount until its patch is acknowledged', async () => {
    let finish!: (value: ListDetail) => void
    api.updateList.mockImplementation(
      () =>
        new Promise<ListDetail>((resolve) => {
          finish = resolve
        }),
    )
    const { container, client, root, router } = await mount()
    try {
      client.setQueryData(queryKeys.list('l2'), { ...list, id: 'l2', email: 'other@example.org' })
      await enter(field(container, 'members'), 'first@example.org')
      await act(async () => action(container, 'members').click())
      await act(async () => {
        await router.navigate({ to: '/lists/$id', params: { id: 'l2' } })
      })
      await act(async () => {
        await router.navigate({ to: '/lists/$id', params: { id: 'l1' } })
      })
      await enter(field(container, 'aliases'), 'pending-alias@example.org')
      await act(async () => {
        container
          .querySelector('form')!
          .dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
      })
      expect(api.updateList).toHaveBeenCalledTimes(1)
      expect(action(container, 'members').disabled).toBe(true)
      expect(action(container, 'aliases').disabled).toBe(true)
      await act(async () =>
        finish({
          ...list,
          members: [...list.members, { address: 'first@example.org', kind: 'external' }],
        }),
      )
      await enter(field(container, 'members'), 'second@example.org')
      await act(async () => action(container, 'members').click())
      expect(api.updateList.mock.calls[1][1]).toEqual({ add_members: ['second@example.org'] })
      await act(async () => finish(list))
    } finally {
      await act(async () => root.unmount())
      client.clear()
    }
  })
})
