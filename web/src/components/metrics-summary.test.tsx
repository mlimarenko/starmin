// @vitest-environment jsdom
import { act } from 'react'
import type { ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import type { Overview, Report, Series, SeriesPoint } from '@/api/endpoints'
import { LANGUAGE_STORAGE_KEY } from '@/i18n'
import { I18nProvider } from '@/i18n/provider'

import { MetricsSummary, ReportTable } from './metrics-summary'
import { MetricsTrend } from './metrics-trend'

function group(sources: string[], value: number | null): Overview['delivered'] {
  return { sources, value }
}

const COUNTERS = ['delivered', 'failed', 'spam', 'blocked'] as const

const unavailable: Overview = {
  polled_at: '2026-09-30T12:00:00Z',
  source_state: { state: 'unavailable', reason: 'connection refused' },
  queue_total: null,
  delivered: group(['stalwart_delivery_delivered_total'], null),
  failed: group(['stalwart_delivery_rcpt_to_failed_total'], null),
  spam: group(['stalwart_message_ingest_spam_total'], null),
  blocked: group(['stalwart_security_ip_blocked_total'], null),
  server: {
    users: null,
    domains: null,
    memory_bytes: null,
    smtp_connections: null,
    imap_connections: null,
    delivery_connections: null,
    http_connections: null,
    pop3_connections: null,
    sieve_connections: null,
  },
  activity: {
    imap_appended: group(['stalwart_message_ingest_imap_append_total'], null),
    auth_success: group(['stalwart_auth_success_total'], null),
    auth_failed: group(['stalwart_auth_failed_total'], null),
    jmap_calls: group(['stalwart_jmap_method_call_total'], null),
  },
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.setItem(LANGUAGE_STORAGE_KEY, 'en')
})

afterEach(() => {
  document.body.innerHTML = ''
  localStorage.clear()
  vi.unstubAllGlobals()
})

async function render(
  node: ReactNode,
): Promise<{ container: HTMLElement; root: { unmount: () => void } }> {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  await act(async () => {
    root.render(<I18nProvider>{node}</I18nProvider>)
  })
  return { container, root }
}

function value(container: HTMLElement, key: string): string | null {
  return container.querySelector(`[data-testid="metric-${key}"]`)?.textContent ?? null
}

describe('MetricsSummary', () => {
  it('warns and shows no zero for counters when the metrics source is not ok', async () => {
    // The queue total is an independent native source and must survive a dead Prometheus source.
    const { container, root } = await render(
      <MetricsSummary overview={{ ...unavailable, queue_total: 3 }} />,
    )
    try {
      const warning = container.querySelector('[data-testid="metrics-source-warning"]')
      expect(warning).not.toBeNull()
      expect(warning?.textContent).toContain('Metrics are unavailable')
      expect(warning?.textContent).toContain('connection refused')

      for (const key of COUNTERS) {
        expect(value(container, key), key).toBeNull()
      }
      expect(container.innerHTML).not.toContain('>0<')
      expect(value(container, 'queue')).toBe('3')
      expect(container.querySelector('[data-testid="queue-unavailable"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('shows the summed counters without a warning when the source is ok', async () => {
    const ok: Overview = {
      ...unavailable,
      source_state: { state: 'ok' },
      delivered: group(['stalwart_delivery_delivered_total'], 7),
      failed: group(['stalwart_delivery_rcpt_to_failed_total'], 1),
      spam: group(['stalwart_message_ingest_spam_total'], 4),
      blocked: group(['stalwart_security_ip_blocked_total'], 2),
      queue_total: 5,
    }
    const { container, root } = await render(<MetricsSummary overview={ok} />)
    try {
      expect(container.querySelector('[data-testid="metrics-source-warning"]')).toBeNull()
      expect(value(container, 'delivered')).toBe('7')
      expect(value(container, 'queue')).toBe('5')
      expect(container.querySelector('[data-testid="metrics-unknown-hint"]')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('explains an ok source with absent counters as unknown, not zero', async () => {
    // Missing counters must not appear as observed zeroes.
    const okWithNoCounters: Overview = {
      ...unavailable,
      source_state: { state: 'ok' },
      queue_total: 5,
    }
    const { container, root } = await render(<MetricsSummary overview={okWithNoCounters} />)
    try {
      for (const key of COUNTERS) {
        expect(value(container, key), key).toBeNull()
      }
      const hint = container.querySelector('[data-testid="metrics-unknown-hint"]')
      expect(hint).not.toBeNull()
      expect(hint?.textContent).toContain('No SMTP statistics available')
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('renders an honest unknown queue count instead of a fabricated zero', async () => {
    const { container, root } = await render(<MetricsSummary overview={unavailable} />)
    try {
      expect(value(container, 'queue')).toBe('—')
      expect(container.querySelector('[data-testid="queue-unavailable"]')?.textContent).toContain(
        'could not be read',
      )
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('shows native gauges and IMAP activity without a wall of absent SMTP tiles', async () => {
    const native: Overview = {
      ...unavailable,
      source_state: { state: 'ok' },
      queue_total: 0,
      server: {
        ...unavailable.server,
        users: 42,
        domains: 2,
        memory_bytes: 2097152,
        imap_connections: 0,
      },
      activity: {
        ...unavailable.activity,
        imap_appended: group(['stalwart_message_ingest_imap_append_total'], 127),
        auth_failed: group(['stalwart_auth_failed_total'], 0),
      },
    }
    const { container, root } = await render(<MetricsSummary overview={native} />)
    try {
      expect(value(container, 'users')).toBe('42')
      expect(value(container, 'domains')).toBe('2')
      expect(value(container, 'memory')).toBe('2.0 MiB')
      expect(value(container, 'queue')).toBe('0')
      expect(value(container, 'imap_appended')).toBe('127')
      expect(value(container, 'auth_failed')).toBe('0')
      expect(value(container, 'imap_connections')).toBe('0')
      expect(container.querySelector('[data-testid="metrics-source-warning"]')).toBeNull()
      expect(container.textContent).toContain('Counters since the server started.')
    } finally {
      await act(async () => root.unmount())
    }
  })
})

describe('MetricsTrend', () => {
  function point(at: string, imap: number | null, flags: Partial<SeriesPoint> = {}): SeriesPoint {
    return {
      polled_at: at,
      source_state: { state: 'ok' },
      delivered: null,
      spam: null,
      blocked: null,
      imap_appended: imap,
      auth_success: null,
      auth_failed: null,
      jmap_calls: null,
      memory_bytes: null,
      reset_detected: false,
      gap_detected: false,
      ...flags,
    }
  }
  function series(reason: Series['coverage']['reason']): Series {
    return {
      window: '24h',
      from: '2026-09-29T12:00:00Z',
      to: '2026-09-30T12:00:00Z',
      expected_interval_seconds: 60,
      points: [],
      coverage: {
        sample_count: 1440,
        expected_samples: 1440,
        covered_seconds: 86400,
        requested_seconds: 86400,
        complete: false,
        reason,
      },
    }
  }

  it('names a reset instead of calling a full window partial', async () => {
    const { container, root } = await render(<MetricsTrend series={series('reset')} />)
    try {
      const text = container.textContent ?? ''
      expect(text).toContain('reset')
      expect(text).not.toContain('1440 of 1440')
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('charts existing IMAP-only history with actual time spacing and no fabricated SMTP line', async () => {
    const history: Series = {
      ...series('partial'),
      from: '2026-09-30T11:00:00Z',
      to: '2026-09-30T12:00:00Z',
      points: [
        point('2026-09-30T11:00:00Z', 0),
        point('2026-09-30T11:15:00Z', 5),
        point('2026-09-30T12:00:00Z', 10),
      ],
    }
    const { container, root } = await render(<MetricsTrend series={history} />)
    try {
      expect(container.querySelector('svg[role="img"]')?.getAttribute('aria-label')).toContain(
        'IMAP additions',
      )
      expect(container.querySelector('polyline')?.getAttribute('points')).toBe(
        '0.000,48.000 25.000,24.000 100.000,0.000',
      )
      expect(container.querySelectorAll('polyline')).toHaveLength(1)
      expect(container.textContent).not.toContain('No stored measurements')
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('breaks the graph at scrape gaps, resets and unknown samples without discarding valid samples', async () => {
    const history: Series = {
      ...series('gap'),
      from: '2026-09-30T11:00:00Z',
      to: '2026-09-30T12:00:00Z',
      points: [
        point('2026-09-30T11:00:00Z', 2),
        point('2026-09-30T11:05:00Z', 4),
        point('2026-09-30T11:30:00Z', 6, { gap_detected: true }),
        point('2026-09-30T11:35:00Z', null),
        point('2026-09-30T11:40:00Z', 1, { reset_detected: true }),
        point('2026-09-30T11:45:00Z', 2),
      ],
    }
    const { container, root } = await render(<MetricsTrend series={history} />)
    try {
      expect(container.querySelectorAll('polyline')).toHaveLength(2)
      expect(container.querySelectorAll('circle')).toHaveLength(1)
      expect(container.querySelector('[data-testid="metrics-coverage"]')?.textContent).toContain(
        'gap',
      )
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('does not print a self-contradictory sample count for a partial window', async () => {
    // A mid-window scrape-interval change can make the stored count meet the last-interval
    // estimate while the window is still not fully stored; the message must not print those
    // counts, only the covered and requested seconds that cannot contradict each other.
    const contradictory: Series = {
      ...series('partial'),
      coverage: {
        sample_count: 1440,
        expected_samples: 1440,
        covered_seconds: 3600,
        requested_seconds: 86400,
        complete: false,
        reason: 'partial',
      },
    }
    const { container, root } = await render(<MetricsTrend series={contradictory} />)
    try {
      const text = container.textContent ?? ''
      expect(text).toContain('Incomplete')
      expect(text).not.toContain('samples')
      expect(text).not.toContain('1440')
      expect(text).toContain('3600 of 86400')
    } finally {
      await act(async () => root.unmount())
    }
  })

  it('names a gap and an unavailable source distinctly', async () => {
    const gap = await render(<MetricsTrend series={series('gap')} />)
    try {
      expect(gap.container.textContent).toContain('gap')
    } finally {
      await act(async () => gap.root.unmount())
    }
    const down = await render(<MetricsTrend series={series('unavailable')} />)
    try {
      expect(down.container.textContent).toContain('Metrics were unavailable')
    } finally {
      await act(async () => down.root.unmount())
    }
  })
})

describe('ReportTable', () => {
  it('renders the typed warning instead of fabricated zero rows when the source is unavailable', async () => {
    const report: Report = {
      kind: 'spam',
      source_state: { state: 'auth_failed' },
      categories: [
        { name: 'ingested_spam', sources: ['stalwart_message_ingest_spam_total'], value: null },
        { name: 'classifications', sources: ['stalwart_spam_classify_total'], value: null },
      ],
    }
    const { container, root } = await render(<ReportTable report={report} />)
    try {
      expect(container.querySelector('[data-testid="metrics-source-warning"]')).not.toBeNull()
      expect(container.querySelectorAll('[data-testid^="report-"]')).toHaveLength(0)
      expect(container.querySelector('table')).toBeNull()
    } finally {
      await act(async () => root.unmount())
    }
  })
})
