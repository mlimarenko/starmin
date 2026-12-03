// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { createMemoryHistory, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { ApiError } from '@/api/client'
import { queryKeys } from '@/api/queries'
import { findErrorMessage, LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'
import { routeTree } from '@/routeTree.gen'

const api = vi.hoisted(() => ({ reset: vi.fn() }))
vi.mock('@/components/app-shell', () => ({ AppShell: () => <Outlet /> }))
vi.mock('@/components/ui/sonner', () => ({ Toaster: () => null }))
vi.mock('@/components/mailbox-overview', () => ({ MailboxOverview: () => null }))
vi.mock('@/components/mailbox-rules', () => ({ MailboxRules: () => null }))
vi.mock('@/components/mailbox-mail', () => ({ MailboxMail: () => null }))
vi.mock('@/lib/format', async (original) => ({
  ...(await original<typeof import('@/lib/format')>()),
  generatePassword: () => 'synthetic-generated-not-a-credential',
}))
vi.mock('@/api/endpoints', async (original) => ({
  ...(await original<typeof import('@/api/endpoints')>()),
  authMe: async () => ({ can_manage: true, can_view_rules: false, can_manage_mail: false }),
  setAccountPassword: api.reset,
}))

let root: Root
let client: QueryClient
let container: HTMLDivElement
const synthetic = 'synthetic-manual-not-a-credential'
function button(label: string) {
  return [...document.querySelectorAll('button')].find(
    (element) => element.textContent?.trim() === label,
  )!
}
function field() {
  return document.getElementById('new-password') as HTMLInputElement
}
async function type(value: string) {
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field(), value)
    field().dispatchEvent(new Event('input', { bubbles: true }))
  })
}
async function click(label: string) {
  await act(async () => button(label).click())
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 5))
  })
}

beforeEach(async () => {
  vi.resetAllMocks()
  api.reset.mockResolvedValue(undefined)
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.spyOn(window, 'scrollTo').mockImplementation(() => {})
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
  client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  client.setQueryData(queryKeys.account('selected'), {
    id: 'selected',
    email: 'selected@example.com',
    aliases: [],
    lists: [],
  })
  const router = createRouter({
    routeTree,
    history: createMemoryHistory({ initialEntries: ['/mailboxes/selected'] }),
    context: { queryClient: client },
  })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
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
  await click('Set password')
})
afterEach(async () => {
  await act(async () => root.unmount())
  client.clear()
  container.remove()
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('accepts a manually entered password and sends exactly that value to the selected mailbox', async () => {
  expect(field().readOnly).toBe(false)
  await type(synthetic)
  await click('Save')
  expect(api.reset).toHaveBeenCalledTimes(1)
  const [id, value] = api.reset.mock.calls[0]
  expect(id === 'selected' && value === synthetic).toBe(true)
  expect(document.getElementById('new-password')).toBeNull()
})

it('allows overwriting generation and starts fresh after cancelling without a mutation', async () => {
  const generate = document.querySelector<HTMLButtonElement>('button[aria-label="Generate"]')!
  await act(async () => generate.click())
  await type(synthetic)
  await click('Cancel')
  expect(api.reset).not.toHaveBeenCalled()
  await click('Set password')
  expect(field().value !== synthetic).toBe(true)
  await act(async () =>
    document.querySelector<HTMLButtonElement>('button[aria-label="Generate"]')!.click(),
  )
  await type(synthetic)
  await click('Save')
  expect(api.reset.mock.calls[0][1] === synthetic).toBe(true)
})

it('keeps failed input editable, translates rejection and clears stale mutation data on cancel', async () => {
  api.reset.mockRejectedValueOnce(
    new ApiError(400, 'validation.password_too_short', 'untrusted backend detail'),
  )
  await type('short')
  await click('Save')
  expect(document.getElementById('new-password')).not.toBeNull()
  expect(document.querySelector('[role="alert"]')?.textContent).toBe(
    findErrorMessage('en', 'validation.password_too_short'),
  )
  expect(document.body.textContent).not.toContain('untrusted backend detail')
  expect(field().disabled || field().readOnly).toBe(false)
  await click('Cancel')
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 5))
  })
  expect(
    client
      .getMutationCache()
      .getAll()
      .some((mutation) => mutation.state.variables != null),
  ).toBe(false)
  await click('Set password')
  expect(document.querySelector('[role="alert"]')).toBeNull()
  expect(api.reset).toHaveBeenCalledTimes(1)
})

it('locks pending controls, dispatches once and releases successful credential mutation data', async () => {
  let complete!: () => void
  api.reset.mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        complete = resolve
      }),
  )
  await type(synthetic)
  await click('Save')
  expect(field().disabled).toBe(true)
  expect(button('Cancel').disabled).toBe(true)
  await click('Cancel')
  expect(api.reset).toHaveBeenCalledTimes(1)
  expect(document.getElementById('new-password')).not.toBeNull()
  await act(async () => complete())
  expect(document.getElementById('new-password')).toBeNull()
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 5))
  })
  expect(
    client
      .getMutationCache()
      .getAll()
      .some((mutation) => mutation.state.variables != null),
  ).toBe(false)
})
