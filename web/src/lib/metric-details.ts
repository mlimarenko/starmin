import type { MetricGroup, Report, serverLogs } from '@/api/endpoints'
import type { MetricsHistoryMode } from '@/components/metrics-trend'

export type LogEvent = NonNullable<Parameters<typeof serverLogs>[0]['event']>

export interface MetricDetail {
  labelKey: string
  value: string
  kind: 'accounts' | 'domains' | 'queue' | 'memory' | 'connections' | 'events' | 'blocks'
  sources?: string[]
  events?: readonly LogEvent[]
  history?: MetricsHistoryMode
  report?: Report['kind']
}

const EVENT_PREFIXES: ReadonlyArray<readonly [string, LogEvent]> = [
  ['stalwart_auth_', 'auth'],
  ['stalwart_security_', 'security'],
  ['stalwart_delivery_', 'delivery'],
  ['stalwart_smtp_', 'smtp'],
  ['stalwart_message_ingest_', 'message-ingest'],
  ['stalwart_spam_', 'spam'],
  ['stalwart_queue_', 'queue'],
  ['stalwart_jmap_', 'jmap'],
]

const EXACT_EVENTS: Readonly<Partial<Record<string, LogEvent>>> = {
  stalwart_message_ingest_spam_total: 'message-ingest-spam',
  stalwart_message_ingest_ham_total: 'message-ingest-ham',
  stalwart_spam_classify_total: 'spam-classify',
  stalwart_spam_dnsbl_error_total: 'spam-dnsbl-error',
  stalwart_spam_pyzor_error_total: 'spam-pyzor-error',
  stalwart_smtp_dkim_fail_total: 'smtp-dkim-fail',
  stalwart_smtp_dkim2_fail_total: 'smtp-dkim2-fail',
  stalwart_smtp_dmarc_fail_total: 'smtp-dmarc-fail',
  stalwart_smtp_spf_ehlo_fail_total: 'smtp-spf-ehlo-fail',
  stalwart_smtp_spf_from_fail_total: 'smtp-spf-from-fail',
  stalwart_smtp_iprev_fail_total: 'smtp-iprev-fail',
}

function relatedEvents(sources: string[]): readonly LogEvent[] | undefined {
  if (!sources.length) return undefined
  const exact = sources.map((source) => EXACT_EVENTS[source])
  if (exact.every((event) => event !== undefined)) return [...new Set(exact)]
  const categories = new Set(
    sources.map((source) => EVENT_PREFIXES.find(([prefix]) => source.startsWith(prefix))?.[1]),
  )
  const [category] = categories
  return categories.size === 1 && category ? [category] : undefined
}

const OVERVIEW: Record<string, Omit<MetricDetail, 'value' | 'sources'>> = {
  users: { labelKey: 'dashboard.server.users', kind: 'accounts' },
  domains: { labelKey: 'dashboard.server.domains', kind: 'domains' },
  queue: { labelKey: 'dashboard.tiles.queue', kind: 'queue' },
  memory: { labelKey: 'dashboard.server.memory', kind: 'memory', history: 'memory' },
  imap_appended: { labelKey: 'dashboard.activity.imap_appended', kind: 'events', history: 'imap' },
  auth_success: { labelKey: 'dashboard.activity.auth_success', kind: 'events', history: 'auth' },
  auth_failed: { labelKey: 'dashboard.activity.auth_failed', kind: 'events', history: 'auth' },
  jmap_calls: { labelKey: 'dashboard.activity.jmap_calls', kind: 'events', history: 'api' },
  delivered: {
    labelKey: 'dashboard.tiles.delivered',
    kind: 'events',
    history: 'mail',
    report: 'queue',
  },
  failed: { labelKey: 'dashboard.tiles.failed', kind: 'events', report: 'errors' },
  spam: { labelKey: 'dashboard.tiles.spam', kind: 'events', report: 'spam' },
  blocked: {
    labelKey: 'dashboard.tiles.blocked',
    kind: 'blocks',
    events: ['security'],
    report: 'blocked',
  },
  smtp_connections: {
    labelKey: 'dashboard.server.smtp_connections',
    kind: 'connections',
    events: ['smtp'],
  },
  imap_connections: {
    labelKey: 'dashboard.server.imap_connections',
    kind: 'connections',
    events: ['imap'],
  },
  delivery_connections: {
    labelKey: 'dashboard.server.delivery_connections',
    kind: 'connections',
    events: ['delivery'],
  },
  http_connections: {
    labelKey: 'dashboard.server.http_connections',
    kind: 'connections',
    events: ['http'],
  },
  pop3_connections: {
    labelKey: 'dashboard.server.pop3_connections',
    kind: 'connections',
    events: ['pop3'],
  },
  sieve_connections: {
    labelKey: 'dashboard.server.sieve_connections',
    kind: 'connections',
    events: ['managesieve'],
  },
}

export function overviewDetail(key: string, value: string, group?: MetricGroup): MetricDetail {
  return {
    ...OVERVIEW[key],
    value,
    sources: group?.sources,
    events: OVERVIEW[key]?.events ?? (group ? relatedEvents(group.sources) : undefined),
  }
}

export function reportDetail(report: Report, row: Report['categories'][number]): MetricDetail {
  return {
    labelKey: 'dashboard.reports.categories.' + row.name,
    value: row.value == null ? '—' : row.value.toLocaleString(),
    kind: report.kind === 'blocked' && row.name !== 'unauthorized' ? 'blocks' : 'events',
    sources: row.sources,
    events: relatedEvents(row.sources),
    report: report.kind,
  }
}
