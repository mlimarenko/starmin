// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterContextProvider,
} from '@tanstack/react-router'

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import type { UseQueryResult } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { DnsblView, FileExtension, SpamRule, SpamTag } from '@/api/endpoints'
import * as api from '@/api/endpoints'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'

import {
  SpamDnsblSection,
  SpamFileExtensionsSection,
  SpamRulesSection,
  SpamTagsSection,
} from './spam-sections'

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

function ok<T>(data: T): UseQueryResult<T> {
  return {
    data,
    isError: false,
    isLoading: false,
    refetch: () => Promise.resolve(),
  } as unknown as UseQueryResult<T>
}

const rules: SpamRule[] = [
  {
    id: 'r1',
    name: 'Block sender',
    kind: 'Email',
    priority: 10,
    enable: true,
    description: 'Rejects a known sender',
    condition: {
      branches: [{ condition: 'header :contains "X-Spam" "yes"', value: 'fileinto "Junk";' }],
      otherwise: 'keep;',
    },
  },
  {
    id: 'r2',
    name: 'Unmapped kind',
    kind: 'Frobnicate',
    priority: 20,
    enable: false,
    description: null,
    condition: null,
  },
]

const tags: SpamTag[] = [
  { id: 't1', tag: 'SPAM', kind: 'Score', score: 5 },
  { id: 't2', tag: 'REJECT', kind: 'Reject', score: null },
]

const extensions: FileExtension[] = [
  {
    id: 'e1',
    extension: 'exe',
    content_types: ['application/x-msdownload', 'application/octet-stream'],
    is_bad: true,
    is_archive: false,
    is_nz: false,
  },
]

const dnsbl: DnsblView = {
  configured: true,
  native_defaults: { ip: 10, domain: 10, email: 10, url: 10 },
  settings: { ip: 1, domain: 2, email: 3, url: 4 },
  servers: [
    {
      id: 'd1',
      name: 'Blocklist',
      kind: 'Ip',
      enable: true,
      description: 'Checks sender IPs',
      zone: { branches: [{ condition: 'ip', value: 'dnsbl.example.org' }], otherwise: 'none' },
      tag: null,
    },
  ],
}

beforeEach(() => {
  // Radix measures switches; jsdom has no layout observer.
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
})

afterEach(() => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  document.body.replaceChildren()
  localStorage.clear()
})

async function mount(element: React.ReactNode) {
  const router = createRouter({ routeTree: createRootRoute(), history: createMemoryHistory() })
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <RouterContextProvider router={router}>
          <I18nProvider>{element}</I18nProvider>
        </RouterContextProvider>
      </QueryClientProvider>,
    ),
  )
  return {
    container,
    render: async (element: React.ReactNode) => {
      await act(async () =>
        root.render(
          <QueryClientProvider client={client}>
            <RouterContextProvider router={router}>
              <I18nProvider>{element}</I18nProvider>
            </RouterContextProvider>
          </QueryClientProvider>,
        ),
      )
    },
    cleanup: async () => {
      await act(async () => root.unmount())
      client.clear()
    },
  }
}

function dataCells(row: Element) {
  return [...row.querySelectorAll('td')].filter((cell) => !cell.querySelector('[role="checkbox"]'))
}

function rowNames(container: HTMLElement): (string | null)[] {
  return [...container.querySelectorAll('tbody tr')].map(
    (row) => dataCells(row)[0]?.textContent ?? null,
  )
}

async function setValue(container: HTMLElement, value: string) {
  const input = container.querySelector('input')!
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('SpamRulesSection', () => {
  it('submits an edited native expression without overwriting metadata', async () => {
    const save = vi.spyOn(api, 'patchSpamRule').mockResolvedValue(rules[0])
    const view = await mount(<SpamRulesSection query={ok(rules)} canEdit />)
    try {
      await act(async () =>
        view.container
          .querySelector<HTMLButtonElement>('button[aria-label="Details: Block sender"]')!
          .click(),
      )
      const field = document.querySelector<HTMLTextAreaElement>('form textarea')!
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(
          field,
          'true',
        )
        field.dispatchEvent(new Event('input', { bubbles: true }))
      })
      await act(async () =>
        document.querySelector<HTMLButtonElement>('form button[type="submit"]')!.click(),
      )
      expect(save).toHaveBeenCalledWith('r1', {
        condition: {
          ...rules[0].condition,
          branches: [{ condition: 'true', value: rules[0].condition!.branches[0].value }],
        },
      })
    } finally {
      await view.cleanup()
    }
  })
  it.each(['saved', 'unsaved'])(
    'rebases untouched metadata after refresh with a %s description draft',
    async (mode) => {
      const save = vi
        .spyOn(api, 'patchSpamRule')
        .mockImplementation(async (id, patch) => ({ ...rules[0], ...patch, id }) as SpamRule)
      const view = await mount(<SpamRulesSection query={ok(rules)} canEdit />)
      const open = async () =>
        act(async () =>
          view.container
            .querySelector<HTMLButtonElement>('button[aria-label="Details: Block sender"]')!
            .click(),
        )
      const edit = async (value: string) =>
        act(async () => {
          const input = document.querySelector<HTMLInputElement>('#spam-rule-description')!
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
            input,
            value,
          )
          input.dispatchEvent(new Event('input', { bubbles: true }))
        })
      try {
        await open()
        await edit('Draft A')
        if (mode === 'saved') {
          await act(async () =>
            document.querySelector<HTMLButtonElement>('form button[type="submit"]')!.click(),
          )
          await vi.waitFor(() => expect(save).toHaveBeenCalledTimes(1))
        }
        await act(async () =>
          [...document.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')]
            .find((button) => button.textContent === 'Close')!
            .click(),
        )
        const fresh = {
          ...rules[0],
          description: mode === 'saved' ? 'Draft A' : rules[0].description,
          enable: false,
          priority: 700,
        }
        await view.render(<SpamRulesSection query={ok([fresh, rules[1]])} canEdit />)
        await open()
        expect(document.querySelector<HTMLInputElement>('#spam-rule-description')!.value).toBe(
          'Draft A',
        )
        await edit('Only description changed')
        await act(async () =>
          document.querySelector<HTMLButtonElement>('form button[type="submit"]')!.click(),
        )
        await vi.waitFor(() =>
          expect(save).toHaveBeenLastCalledWith('r1', { description: 'Only description changed' }),
        )
        expect(document.querySelector<HTMLInputElement>('#spam-rule-priority')!.value).toBe('700')
      } finally {
        await view.cleanup()
      }
    },
  )
  it('offers editing only with ManageSpam and keeps the observer view read-only', async () => {
    const view = await mount(<SpamRulesSection query={ok(rules)} canEdit={false} />)
    try {
      await act(async () =>
        view.container
          .querySelector<HTMLButtonElement>('button[aria-label="Details: Block sender"]')!
          .click(),
      )
      const dialog = document.querySelector('[role="dialog"]')!
      expect(dialog.querySelector('form')).toBeNull()
      expect(dialog.textContent).toContain('header :contains')
    } finally {
      await view.cleanup()
    }
  })

  it('retains a failed draft across closing, submits only changed properties, and displays readback', async () => {
    const save = vi
      .spyOn(api, 'patchSpamRule')
      .mockRejectedValueOnce({ code: 'stalwart.unavailable' })
    const view = await mount(<SpamRulesSection query={ok(rules)} canEdit />)
    const open = async () =>
      act(async () =>
        view.container
          .querySelector<HTMLButtonElement>('button[aria-label="Details: Block sender"]')!
          .click(),
      )
    const edit = async (value: string) => {
      const input = document.querySelector<HTMLInputElement>('#spam-rule-description')!
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(
          input,
          value,
        )
        input.dispatchEvent(new Event('input', { bubbles: true }))
      })
    }
    const submit = async () =>
      act(async () =>
        document.querySelector<HTMLButtonElement>('form button[type="submit"]')!.click(),
      )
    try {
      await open()
      expect(document.querySelector('[role="dialog"]')!.textContent).toContain('may overwrite')
      await edit('Draft description')
      await submit()
      await vi.waitFor(() => expect(document.querySelector('[role="alert"]')).not.toBeNull())
      expect(save).toHaveBeenCalledWith('r1', { description: 'Draft description' })
      expect(document.querySelector<HTMLInputElement>('#spam-rule-description')!.value).toBe(
        'Draft description',
      )
      const close = [
        ...document.querySelectorAll<HTMLButtonElement>('[role="dialog"] button'),
      ].find((button) => button.textContent === 'Close')!
      await act(async () => close.click())
      await open()
      expect(document.querySelector<HTMLInputElement>('#spam-rule-description')!.value).toBe(
        'Draft description',
      )
      const cancel = [...document.querySelectorAll<HTMLButtonElement>('form button')].find(
        (button) => button.textContent === 'Cancel',
      )!
      await act(async () => cancel.click())
      expect(document.querySelector<HTMLInputElement>('#spam-rule-description')!.value).toBe(
        rules[0].description,
      )
      await edit('')
      let resolve!: (value: SpamRule) => void
      save.mockImplementationOnce(
        () =>
          new Promise((done) => {
            resolve = done
          }),
      )
      await submit()
      await vi.waitFor(() =>
        expect(
          document.querySelector<HTMLButtonElement>('form button[type="submit"]')!.disabled,
        ).toBe(true),
      )
      expect(document.querySelector<HTMLInputElement>('#spam-rule-description')!.disabled).toBe(
        true,
      )
      expect(save).toHaveBeenLastCalledWith('r1', { description: null })
      await act(async () => resolve({ ...rules[0], description: 'Native readback' }))
      await view.render(
        <SpamRulesSection
          query={ok([{ ...rules[0], description: 'Native readback' }, rules[1]])}
          canEdit
        />,
      )
      await vi.waitFor(() =>
        expect(document.querySelector<HTMLInputElement>('#spam-rule-description')!.value).toBe(
          'Native readback',
        ),
      )
    } finally {
      await view.cleanup()
    }
  })
  it('renders descriptions, translates known kinds and keeps unknown variants verbatim', async () => {
    const view = await mount(<SpamRulesSection query={ok(rules)} />)
    try {
      expect(view.container.textContent).toContain('Rejects a known sender')
      expect(view.container.textContent).toContain('E-mail')
      expect(view.container.textContent).toContain('Frobnicate')
      expect(view.container.textContent).not.toContain('spam.rules.kinds.Frobnicate')
    } finally {
      await view.cleanup()
    }
  })

  it('searches the description and sorts by priority', async () => {
    const view = await mount(<SpamRulesSection query={ok(rules)} />)
    try {
      await setValue(view.container, 'rejects')
      await vi.waitFor(() => expect(rowNames(view.container)).toEqual(['Block sender']))
      const clear = view.container.querySelector<HTMLButtonElement>('button[aria-label="Clear"]')!
      await act(async () => clear.click())
      expect(rowNames(view.container)).toEqual(['Block sender', 'Unmapped kind'])

      const sort = view.container.querySelector<HTMLButtonElement>(
        'button[aria-label="Priority: Sort ascending"]',
      )!
      await act(async () => sort.click())
      await act(async () => sort.click())
      expect(sort.closest('th')!.getAttribute('aria-sort')).toBe('descending')
      expect(rowNames(view.container)).toEqual(['Unmapped kind', 'Block sender'])
    } finally {
      await view.cleanup()
    }
  })

  it('marks a missing description as absent without inventing text', async () => {
    const view = await mount(<SpamRulesSection query={ok(rules)} />)
    try {
      const secondRow = view.container.querySelectorAll('tbody tr')[1]
      expect(dataCells(secondRow)[1].textContent).toBe('—')
      expect(view.container.textContent).not.toMatch(/no description/i)
    } finally {
      await view.cleanup()
    }
  })

  it('opens the details from a real button and shows the expression branches, not raw JSON', async () => {
    const view = await mount(<SpamRulesSection query={ok(rules)} />)
    try {
      const trigger = [...view.container.querySelectorAll('button')].find(
        (button) => button.textContent === 'Block sender',
      )!
      expect(trigger.tagName).toBe('BUTTON')
      await act(async () => trigger.click())

      const dialog = document.querySelector('[role="dialog"]')!
      expect(dialog).not.toBeNull()
      expect(dialog.textContent).toContain('header :contains "X-Spam" "yes"')
      expect(dialog.textContent).toContain('keep;')
      expect(dialog.textContent).toContain('r1')
      expect(dialog.textContent).toContain('Email')
      expect(dialog.textContent).not.toContain('"branches"')
      expect(dialog.textContent).toContain('Checks email addresses.')
      const technical = dialog.querySelector('details')!
      expect(technical.open).toBe(false)
      expect(technical.querySelector('summary')?.textContent).toContain('Technical expression')
      await act(async () => technical.querySelector('summary')!.click())
      expect(technical.open).toBe(true)
      expect(technical.textContent).toContain('header :contains "X-Spam" "yes"')
    } finally {
      await view.cleanup()
    }
  })

  it('shows an honest missing state for an absent expression', async () => {
    const absent: SpamRule[] = [
      { ...rules[0], id: 'r3', name: 'Without condition', condition: null },
    ]
    const view = await mount(<SpamRulesSection query={ok(absent)} />)
    try {
      const trigger = [...view.container.querySelectorAll('button')].find(
        (button) => button.textContent === 'Without condition',
      )!
      await act(async () => trigger.click())
      expect(document.querySelector('[role="dialog"]')!.textContent).toContain('Not set.')
    } finally {
      await view.cleanup()
    }
  })

  it.each(['en', 'ru'])(
    'explains unknown rule types and missing descriptions honestly in %s',
    async (language) => {
      localStorage.setItem(LANGUAGE_STORAGE_KEY, language)
      const view = await mount(<SpamRulesSection query={ok([rules[1]])} />)
      try {
        const trigger = [...view.container.querySelectorAll('button')].find(
          (button) => button.textContent === 'Unmapped kind',
        )!
        await act(async () => trigger.click())
        const dialog = document.querySelector('[role="dialog"]')!
        expect(dialog.textContent).toContain('Frobnicate')
        expect(dialog.textContent).toContain(
          language === 'en' ? 'unrecognized rule type' : 'неизвестный тип правила',
        )
        expect(dialog.textContent).toContain(
          language === 'en' ? 'provides no description' : 'не передал описание',
        )
        expect(dialog.textContent).not.toContain('spam.guide.')
      } finally {
        await view.cleanup()
      }
    },
  )
})

describe('SpamTagsSection', () => {
  it('changes Score to Reject without sending a nullable score', async () => {
    const save = vi
      .spyOn(api, 'patchSpamTag')
      .mockResolvedValue({ ...tags[0], kind: 'Reject', score: null })
    const view = await mount(<SpamTagsSection query={ok(tags)} canEdit />)
    try {
      await act(async () =>
        view.container.querySelector<HTMLButtonElement>('button[aria-label="Edit: SPAM"]')!.click(),
      )
      const select = document.querySelector<HTMLSelectElement>('[role="dialog"] select')!
      await act(async () => {
        select.value = 'Reject'
        select.dispatchEvent(new Event('change', { bubbles: true }))
      })
      expect(document.querySelector('[role="dialog"] input[type="number"]')).toBeNull()
      await act(async () =>
        document.querySelector<HTMLButtonElement>('[role="dialog"] button[type="submit"]')!.click(),
      )
      expect(save).toHaveBeenCalledWith('t1', { kind: 'Reject' })
    } finally {
      await view.cleanup()
    }
  })

  it('retains a failed tag draft across closing and rebases an untouched score', async () => {
    const save = vi.spyOn(api, 'patchSpamTag').mockRejectedValue({ code: 'stalwart.unavailable' })
    const view = await mount(<SpamTagsSection query={ok(tags)} canEdit />)
    const open = () =>
      act(async () =>
        view.container.querySelector<HTMLButtonElement>('button[aria-label="Edit: SPAM"]')!.click(),
      )
    try {
      await open()
      await setValue(document.querySelector<HTMLElement>('[role="dialog"]')!, 'RENAMED')
      await act(async () =>
        document.querySelector<HTMLButtonElement>('[role="dialog"] button[type="submit"]')!.click(),
      )
      await act(async () =>
        [...document.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')]
          .find((button) => button.textContent === 'Close')!
          .click(),
      )
      await view.render(<SpamTagsSection query={ok([{ ...tags[0], score: 8 }, tags[1]])} canEdit />)
      await open()
      expect(document.querySelector<HTMLInputElement>('[role="dialog"] input')!.value).toBe(
        'RENAMED',
      )
      expect(
        document.querySelector<HTMLInputElement>('[role="dialog"] input[type="number"]')!.value,
      ).toBe('8')
      expect(save).toHaveBeenCalledWith('t1', { tag: 'RENAMED' })
    } finally {
      await view.cleanup()
    }
  })
  it('explains the action and shows a score only where the native tag carries one', async () => {
    const view = await mount(<SpamTagsSection query={ok(tags)} />)
    try {
      expect(view.container.textContent).toContain('Assign a score to the message')
      expect(view.container.textContent).toContain('Reject the message')
      const rows = view.container.querySelectorAll('tbody tr')
      expect(dataCells(rows[0])[2].textContent).toBe('5')
      expect(dataCells(rows[1])[2].textContent).toBe('—')
    } finally {
      await view.cleanup()
    }
  })
})

describe('SpamDnsblSection', () => {
  it.each([0, 1, 2, 3])('rejects zero before submitting DNSBL limit %i', async (index) => {
    const view = await mount(<SpamDnsblSection query={ok(dnsbl)} canEdit />)
    try {
      const input = view.container.querySelectorAll<HTMLInputElement>('form input')[index]
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, '0')
        input.dispatchEvent(new Event('input', { bubbles: true }))
      })
      expect(
        view.container.querySelector<HTMLButtonElement>('form button[type="submit"]')!.disabled,
      ).toBe(true)
      expect(input.min).toBe('1')
    } finally {
      await view.cleanup()
    }
  })
  it('keeps a singleton draft mounted when a refetch fails and recovers', async () => {
    const save = vi.spyOn(api, 'patchSpamDnsblSettings').mockResolvedValue(dnsbl)
    const view = await mount(<SpamDnsblSection query={ok(dnsbl)} canEdit />)
    try {
      await setValue(view.container, '7')
      await view.render(
        <SpamDnsblSection
          query={
            {
              ...ok(dnsbl),
              isError: true,
              error: { code: 'stalwart.unavailable' },
            } as unknown as UseQueryResult<DnsblView>
          }
          canEdit
        />,
      )
      expect(view.container.querySelector('form input')?.getAttribute('value')).toBe('7')
      await view.render(
        <SpamDnsblSection
          query={ok({ ...dnsbl, settings: { ...dnsbl.settings!, url: 9 } })}
          canEdit
        />,
      )
      await act(async () =>
        view.container.querySelector<HTMLButtonElement>('form button[type="submit"]')!.click(),
      )
      expect(save).toHaveBeenCalledTimes(1)
      expect(save.mock.calls[0][0]).toEqual({ ip: 7 })
    } finally {
      await view.cleanup()
    }
  })
  it('shows the description and zone expression and marks a missing tag honestly', async () => {
    const view = await mount(<SpamDnsblSection query={ok(dnsbl)} />)
    try {
      expect(view.container.textContent).toContain('Checks sender IPs')
      const trigger = [...view.container.querySelectorAll('button')].find(
        (button) => button.textContent === 'Blocklist',
      )!
      await act(async () => trigger.click())
      const dialog = document.querySelector('[role="dialog"]')!
      expect(dialog.textContent).toContain('dnsbl.example.org')
      expect(dialog.textContent).toContain('Checks sender IPs')
      expect(dialog.textContent).toContain('Not set.')
    } finally {
      await view.cleanup()
    }
  })
})

describe('SpamFileExtensionsSection', () => {
  it('renders the MIME content types and facets them as exact values', async () => {
    const view = await mount(<SpamFileExtensionsSection query={ok(extensions)} />)
    try {
      expect(view.container.textContent).toContain('application/x-msdownload')
      await act(async () => {
        const filter = view.container.querySelector('button[aria-label="Filter: Content types"]')!
        ;(filter as HTMLButtonElement).click()
      })
      const options = [
        ...document.querySelectorAll('[data-slot="popover-content"] [role="checkbox"]'),
      ]
      expect(options).toHaveLength(2)
      expect(document.body.textContent).toContain('application/octet-stream')
    } finally {
      await view.cleanup()
    }
  })
})
