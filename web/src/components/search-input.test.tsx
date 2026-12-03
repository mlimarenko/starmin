// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Link,
  Outlet,
  RouterProvider,
  RouterContextProvider,
} from '@tanstack/react-router'
import { afterEach, expect, it, vi } from 'vitest'
import { I18nProvider } from '@/i18n/provider'
import { SearchInput } from './search-input'

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
  document.body.replaceChildren()
  localStorage.clear()
})

it.each(['link', 'programmatic'] as const)(
  'preserves a later %s detail navigation while an earlier debounced search is pending',
  async (intent) => {
    // jsdom has no scroll implementation; routing behavior is exercised normally.
    vi.spyOn(window, 'scrollTo').mockImplementation(() => {})
    let releaseDetail!: () => void
    const detailGate = new Promise<void>((resolve) => {
      releaseDetail = resolve
    })
    const rootRoute = createRootRoute({ component: Outlet })
    const listRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: '/mailboxes',
      validateSearch: (search: Record<string, unknown>) => ({
        q: typeof search.q === 'string' ? search.q : '',
      }),
      component: () => {
        return (
          <I18nProvider>
            <SearchInput
              value=""
              onChange={(q) => void router.navigate({ to: '/mailboxes', search: { q } })}
            />
            <Link to="/mailboxes/$id" params={{ id: 'fixture' }}>
              fixture@example.com
            </Link>
          </I18nProvider>
        )
      },
    })
    const detailRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: '/mailboxes/$id',
      beforeLoad: () => detailGate,
      component: () => <h1>fixture@example.com</h1>,
    })
    const router = createRouter({
      routeTree: rootRoute.addChildren([listRoute, detailRoute]),
      history: createMemoryHistory({ initialEntries: ['/mailboxes'] }),
      defaultPendingMs: 10_000,
    })
    await router.load()
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    await act(async () => root.render(<RouterProvider router={router} />))
    vi.useFakeTimers()
    const settled = new Promise<void>((resolve) => {
      const unsubscribe = router.subscribe('onResolved', () => {
        unsubscribe()
        resolve()
      })
    })
    try {
      await act(async () => {
        const input = container.querySelector('input')!
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
          input,
          'fixture',
        )
        input.dispatchEvent(new Event('input', { bubbles: true }))
      })
      await act(async () => {
        if (intent === 'link')
          container
            .querySelector('a')!
            .dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, button: 0 }))
        else void router.navigate({ to: '/mailboxes/$id', params: { id: 'fixture' } })
      })
      expect(router.state.location.pathname).toBe('/mailboxes/fixture')
      expect(container.querySelector('input')).not.toBeNull()
      await act(async () => {
        await vi.advanceTimersByTimeAsync(300)
      })
      releaseDetail()
      await act(async () => {
        await settled
      })
      expect(router.state.location.pathname).toBe('/mailboxes/fixture')
      expect(container.querySelector('h1')?.textContent).toBe('fixture@example.com')
    } finally {
      releaseDetail()
      await act(async () => root.unmount())
    }
  },
)

it.each([
  ['sort', ''],
  ['page', ''],
  ['sort', 'authoritative'],
  ['page', 'authoritative'],
] as const)(
  'reconciles a cancelled draft on %s navigation with query %j',
  async (intent, authoritative) => {
    vi.spyOn(window, 'scrollTo').mockImplementation(() => {}) // jsdom has no scroll implementation.
    const searches = vi.fn()
    const rootRoute = createRootRoute({ component: Outlet })
    const listRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: '/mailboxes',
      validateSearch: (search: Record<string, unknown>) => ({
        q: typeof search.q === 'string' ? search.q : '',
        sort_by: typeof search.sort_by === 'string' ? search.sort_by : undefined,
        page: typeof search.page === 'number' ? search.page : undefined,
      }),
      component: function Mailboxes() {
        const { q } = listRoute.useSearch() as { q: string }
        return (
          <I18nProvider>
            <SearchInput
              value={q}
              onChange={(next) => {
                searches(next)
                void router.navigate({ to: '/mailboxes', search: (prev) => ({ ...prev, q: next }) })
              }}
            />
            <button
              onClick={() =>
                void router.navigate({
                  to: '/mailboxes',
                  search: (prev) => ({ ...prev, sort_by: 'email' }),
                })
              }
            >
              Sort
            </button>
            <button
              onClick={() =>
                void router.navigate({ to: '/mailboxes', search: (prev) => ({ ...prev, page: 1 }) })
              }
            >
              Page
            </button>
          </I18nProvider>
        )
      },
    })
    const router = createRouter({
      routeTree: rootRoute.addChildren([listRoute]),
      history: createMemoryHistory({ initialEntries: [`/mailboxes?q=${authoritative}`] }),
    })
    await router.load()
    const container = document.createElement('div')
    document.body.append(container)
    const root = createRoot(container)
    await act(async () => root.render(<RouterProvider router={router} />))
    vi.useFakeTimers()
    try {
      await act(async () => {
        const input = container.querySelector('input')!
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
          input,
          'fixture',
        )
        input.dispatchEvent(new Event('input', { bubbles: true }))
      })
      expect(container.querySelector('input')!.value).toBe('fixture')
      const settled = new Promise<void>((resolve) => {
        const unsubscribe = router.subscribe('onResolved', () => {
          unsubscribe()
          resolve()
        })
      })
      await act(async () => {
        ;[...container.querySelectorAll('button')]
          .find((button) => button.textContent === (intent === 'sort' ? 'Sort' : 'Page'))!
          .click()
        await settled
      })
      expect(router.state.location.search.q).toBe(authoritative)
      expect(container.querySelector('input')!.value).toBe(authoritative)
      await act(async () => {
        await vi.advanceTimersByTimeAsync(300)
      })
      expect(searches).not.toHaveBeenCalled()
      expect(router.state.location.search.q).toBe(authoritative)
    } finally {
      await act(async () => root.unmount())
    }
  },
)

it('preserves newer typing when an older search navigation commits', async () => {
  vi.spyOn(window, 'scrollTo').mockImplementation(() => {}) // jsdom does not implement scrolling.
  let release!: () => void
  let started!: () => void
  const gate = new Promise<void>((resolve) => {
    release = resolve
  })
  const pending = new Promise<void>((resolve) => {
    started = resolve
  })
  const rootRoute = createRootRoute({ component: Outlet })
  const appRoute = createRoute({
    getParentRoute: () => rootRoute,
    id: '_app',
    component: Outlet,
    beforeLoad: async ({ location }) => {
      if ((location.search as { q?: string }).q === 'a') {
        started()
        await gate
      }
    },
  })
  const listRoute = createRoute({
    getParentRoute: () => appRoute,
    path: '/mailboxes',
    validateSearch: (search: Record<string, unknown>) => ({
      q: typeof search.q === 'string' ? search.q : '',
    }),
    component: function Mailboxes() {
      const { q } = listRoute.useSearch() as { q: string }
      return (
        <I18nProvider>
          <SearchInput
            value={q}
            onChange={(next) => void router.navigate({ to: '/mailboxes', search: { q: next } })}
          />
          <output>{q}</output>
        </I18nProvider>
      )
    },
  })
  const router = createRouter({
    routeTree: rootRoute.addChildren([appRoute.addChildren([listRoute])]),
    history: createMemoryHistory({ initialEntries: ['/mailboxes'] }),
    defaultPendingMs: 10_000,
  })
  await router.load()
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () => root.render(<RouterProvider router={router} />))
  vi.useFakeTimers()
  const resolved = () =>
    new Promise<void>((resolve) => {
      const unsubscribe = router.subscribe('onResolved', () => {
        unsubscribe()
        resolve()
      })
    })
  async function type(value: string) {
    await act(async () => {
      const input = container.querySelector('input')!
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value)
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
  }
  try {
    await type('a')
    const olderCommit = resolved()
    await act(async () => {
      await vi.advanceTimersByTimeAsync(300)
      await pending
    })
    expect(container.querySelector('output')!.textContent).toBe('')
    await type('ab')
    await act(async () => {
      release()
      await olderCommit
    })
    expect(container.querySelector('output')!.textContent).toBe('a')
    expect(container.querySelector('input')!.value).toBe('ab')
    const newerCommit = resolved()
    await act(async () => {
      await vi.advanceTimersByTimeAsync(300)
      await newerCommit
    })
    expect(container.querySelector('output')!.textContent).toBe('ab')
    expect(container.querySelector('input')!.value).toBe('ab')
  } finally {
    release()
    await act(async () => root.unmount())
  }
})

it('keeps ordinary searches debounced and cancels outstanding work on unmount', async () => {
  const router = createRouter({ routeTree: createRootRoute(), history: createMemoryHistory() })
  const onChange = vi.fn()
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () =>
    root.render(
      <RouterContextProvider router={router}>
        <I18nProvider>
          <SearchInput value="" onChange={onChange} />
        </I18nProvider>
      </RouterContextProvider>,
    ),
  )
  vi.useFakeTimers()
  async function type(value: string) {
    await act(async () => {
      const input = container.querySelector('input')!
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value)
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
  }
  await type('first')
  await act(async () => {
    await vi.advanceTimersByTimeAsync(299)
  })
  expect(onChange).not.toHaveBeenCalled()
  await type('latest')
  await act(async () => {
    await vi.advanceTimersByTimeAsync(300)
  })
  expect(onChange).toHaveBeenCalledExactlyOnceWith('latest')
  await type('abandoned')
  await act(async () => root.unmount())
  await act(async () => {
    await vi.advanceTimersByTimeAsync(300)
  })
  expect(onChange).toHaveBeenCalledTimes(1)
})
