import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'

import { I18nProvider } from '@/i18n/provider'

import type {
  AddToListState,
  BulkRequest,
  BulkResponse,
  BulkTarget,
  MailboxBulkActionsProps,
} from './mailbox-bulk-actions'
import { MailboxBulkActions } from './mailbox-bulk-actions'
import { parseBulkQuota } from '@/lib/bulk-quota'

const targets: BulkTarget[] = [
  { id: 'a', email: 'alice@example.com' },
  { id: 'b', email: 'bob@example.com' },
]

const emptyAddToList: AddToListState = {
  lists: [],
  listsLoading: false,
  listsFailed: false,
  pending: false,
  result: null,
  error: null,
  onAdd: () => {},
  onClearResult: () => {},
}

const handleSubmit: (request: BulkRequest) => void = () => {}

beforeEach(() => {
  // Pin the catalogue: without a browser the provider reads the ambient locale.
  vi.stubGlobal('localStorage', { getItem: () => 'en', setItem: () => {} })
})

afterEach(() => {
  vi.unstubAllGlobals()
})

/** Render the component in the English catalogue without a DOM. */
function render(overrides: Partial<MailboxBulkActionsProps> = {}): string {
  return renderToStaticMarkup(
    <I18nProvider>
      <MailboxBulkActions
        targets={targets}
        pending={false}
        result={null}
        error={null}
        onSubmit={handleSubmit}
        onClearResult={() => {}}
        onClearSelection={() => {}}
        {...overrides}
      />
    </I18nProvider>,
  )
}

describe('MailboxBulkActions', () => {
  it('renders nothing without a selection', () => {
    expect(render({ targets: [] })).toBe('')
  })

  it('presents the lock, unlock and quota actions', () => {
    const html = render()
    expect(html).toContain('Lock sign-in')
    expect(html).toContain('Unlock')
    expect(html).toContain('Set quota')
  })

  it('disables the actions while a submit is pending', () => {
    const html = render({ pending: true })
    expect(html).toContain('disabled')
    expect(html).toContain('Applying')
  })

  it('translates a per-target error code and never shows the raw code', () => {
    const result: BulkResponse = {
      succeeded: 1,
      failed: 1,
      results: [
        { id: 'a', email: 'alice@example.com', outcome: 'ok' },
        { id: 'b', email: 'bob@example.com', outcome: 'error', code: 'stalwart.unavailable' },
      ],
    }
    const html = render({ result })
    expect(html).toContain('The mail server is unavailable.')
    expect(html).not.toContain('stalwart.unavailable')
  })

  it('falls back to a generic text for an untranslated code', () => {
    const result: BulkResponse = {
      succeeded: 0,
      failed: 1,
      results: [{ id: 'b', email: 'bob@example.com', outcome: 'error', code: 'weird.code' }],
    }
    const html = render({ result })
    expect(html).toContain('Unknown error')
    expect(html).not.toContain('weird.code')
  })

  it('shows the succeeded and failed counts', () => {
    const result: BulkResponse = { succeeded: 2, failed: 0, results: [] }
    const html = render({ result })
    expect(html).toContain('2 completed')
  })

  it('keeps a partial result visible if a filter removes the selected rows', () => {
    const result: BulkResponse = {
      succeeded: 1,
      failed: 1,
      results: [
        { id: 'a', email: 'alice@example.com', outcome: 'ok' },
        { id: 'b', email: 'bob@example.com', outcome: 'error', code: 'stalwart.unavailable' },
      ],
    }
    const html = render({ targets: [], result })
    expect(html).toContain('1 completed')
    expect(html).toContain('1 failed')
    expect(html).not.toContain('Lock sign-in')
  })

  it('renders a named action group with the selection count', () => {
    const html = render()
    expect(html).toContain('role="group" aria-label="Selection actions"')
    expect(html).toContain('2 selected')
    expect(html).toContain('Clear selection')
  })

  it('offers the add-to-list action only when a list source is wired', () => {
    expect(render()).not.toContain('Add to a list')
    const html = render({
      addToList: {
        ...emptyAddToList,
        lists: [{ id: 'l1', email: 'team@example.com' }],
      },
    })
    expect(html).toContain('Add to a list')
  })

  it('reports the add-to-list outcome separately from the bulk outcome', () => {
    const html = render({
      targets: [],
      addToList: {
        ...emptyAddToList,
        result: { added: ['alice@example.com', 'bob@example.com'], alreadyMembers: [] },
      },
    })
    expect(html).toContain('2 added')
    expect(html).not.toContain('2 completed')
  })

  it('says the addresses were already members when nothing new was added', () => {
    const html = render({
      targets: [],
      addToList: {
        ...emptyAddToList,
        result: { added: [], alreadyMembers: ['alice@example.com'] },
      },
    })
    expect(html).toContain('1 already members')
    expect(html).not.toContain('0 added')
  })

  it('lets the operator dismiss a failed add-to-list alert', () => {
    const html = render({
      targets: [],
      addToList: { ...emptyAddToList, error: { code: 'stalwart.unavailable', message: 'down' } },
    })
    expect(html).toContain('role="alert"')
    expect(html).toContain('The mail server is unavailable.')
    expect(html.match(/Dismiss/g)?.length).toBe(1)
  })
})

describe('parseBulkQuota', () => {
  it('requires an explicit zero to remove all quota limits', () => {
    expect(parseBulkQuota('', 'GiB')).toBeNull()
    expect(parseBulkQuota('0', 'MiB')).toBe(0)
  })

  it('rejects mistyped, negative, fractional-byte and unsafe quotas', () => {
    for (const value of ['NaN', '4junk', '-1', '1e8', '0.00000001', '999999999999']) {
      expect(parseBulkQuota(value, 'GiB')).toBeNull()
    }
  })

  it('accepts decimal MiB or GiB input with the binary byte conversion', () => {
    expect(parseBulkQuota('1.5', 'GiB')).toBe(1610612736)
    expect(parseBulkQuota('2,5', 'MiB')).toBe(2621440)
  })
})
