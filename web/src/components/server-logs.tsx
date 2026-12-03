import { useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { ChevronDown } from 'lucide-react'

import { serverLogs } from '@/api/endpoints'
import { LoadingState } from '@/components/data-state'
import { LocalDataTable } from '@/components/table/controls'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from '@/components/ui/dialog'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { useI18n } from '@/i18n/provider'
import type { LogEvent } from '@/lib/metric-details'
import { formatBytes, formatDateTime } from '@/lib/format'

type EventEntry = Awaited<ReturnType<typeof serverLogs>>['entries'][number]

const CONTEXT_FIELDS = [
  'accountName',
  'accountId',
  'remoteIp',
  'from',
  'to',
  'reason',
  'result',
  'details',
  'queueId',
  'mailboxName',
]

/** One page is enough for a metric detail; browsing belongs to the full event log. */
const RELATED_LIMIT = 20

function logKey(entry: EventEntry) {
  return `${entry.timestamp}/${entry.code}/${entry.id}`
}

function useLogFormat() {
  const { t } = useI18n()
  const eventName = (code: string) => {
    const key = 'server.logs.events.' + code.replaceAll('.', '_')
    const translated = t(key)
    return translated === key ? code : translated
  }
  const fieldName = (key: string) =>
    key
      .split('.')
      .map((part) => {
        const label = 'server.logs.fields.' + part
        const translated = t(label)
        return translated === label ? part : translated
      })
      .join(' / ')
  const fieldValue = ({ key, value }: EventEntry['details'][number]) => {
    const field = key.split('.').at(-1)
    if (field === 'causedBy' && eventName(value) !== value) return `${eventName(value)} (${value})`
    return field === 'size' && /^\d+$/.test(value) && Number.isSafeInteger(Number(value))
      ? formatBytes(Number(value))
      : value
  }
  const context = (entry: EventEntry) => {
    const preferred = entry.details.filter((field) => CONTEXT_FIELDS.includes(field.key))
    return (preferred.length ? preferred : entry.details)
      .slice(0, 3)
      .map((field) => `${fieldName(field.key)}: ${fieldValue(field)}`)
      .join(' · ')
  }
  return { eventName, fieldName, fieldValue, context }
}

function LogEntryDetails({ entry }: { entry: EventEntry }) {
  const { t } = useI18n()
  const { fieldName, fieldValue } = useLogFormat()
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <code className="break-all text-xs text-muted-foreground">{entry.code}</code>
      {entry.details.length ? (
        <dl className="grid min-w-0 grid-cols-1 gap-4 sm:grid-cols-2">
          {entry.details.map((field, index) => (
            <div key={field.key + ':' + index} className="flex min-w-0 flex-col gap-1">
              <dt className="text-xs text-muted-foreground">{fieldName(field.key)}</dt>
              <dd className="whitespace-pre-wrap break-words text-sm [overflow-wrap:anywhere]">
                {fieldValue(field)}
              </dd>
            </div>
          ))}
        </dl>
      ) : (
        <p className="text-sm text-muted-foreground">{t('server.logs.noDetails')}</p>
      )}
      {entry.details_omitted ? (
        <p className="text-xs text-muted-foreground">{t('server.logs.detailsOmitted')}</p>
      ) : null}
    </div>
  )
}

function LogEntrySummary({ entry }: { entry: EventEntry }) {
  const { t } = useI18n()
  const { eventName, context } = useLogFormat()
  return (
    <summary className="flex cursor-pointer list-none flex-wrap items-center gap-x-3 gap-y-1 rounded-md px-3 py-2 text-sm hover:bg-accent [&::-webkit-details-marker]:hidden">
      <time className="text-muted-foreground" dateTime={entry.timestamp}>
        {formatDateTime(entry.timestamp)}
      </time>
      <Badge variant={entry.level === 'error' ? 'destructive' : 'secondary'}>
        {t('server.logs.levels.' + entry.level)}
      </Badge>
      <span className="font-medium">{eventName(entry.code)}</span>
      <span className="min-w-0 flex-1 truncate text-muted-foreground">{context(entry)}</span>
      <ChevronDown
        className="size-4 shrink-0 text-muted-foreground transition-transform group-open:rotate-180"
        aria-hidden
      />
    </summary>
  )
}

/**
 * Related entries for one metric. It deliberately has no search, filters or paging: the full
 * event log owns those controls, while this view renders one bounded page and says when that
 * page is not the whole history.
 */
export function RelatedServerLogs({ events }: { events: readonly LogEvent[] }) {
  const { t } = useI18n()
  const logs = useQuery({
    queryKey: ['server', 'logs', 'related', events, RELATED_LIMIT],
    queryFn: async () => {
      const pages = await Promise.all(
        events.map((event) => serverLogs({ limit: RELATED_LIMIT, event })),
      )
      const unique = new Map(
        pages.flatMap((page) => page.entries.map((entry) => [logKey(entry), entry] as const)),
      )
      const ordered = [...unique.values()].sort((left, right) =>
        right.timestamp.localeCompare(left.timestamp),
      )
      // Separate native pages only agree on time to the second. Keep all received ties
      // at the cutoff instead of discarding one selector's matches by request order.
      const cutoff = ordered[RELATED_LIMIT - 1]?.timestamp
      const entries = cutoff ? ordered.filter((entry) => entry.timestamp >= cutoff) : ordered
      return {
        entries,
        available: pages.every((page) => page.available),
        limited: pages.some((page) => page.pagination_limited),
        hasMore: ordered.length > entries.length || pages.some((page) => page.next_cursor),
      }
    },
    retry: false,
    refetchOnWindowFocus: false,
  })
  const entries = logs.data?.entries ?? []
  return (
    <section className="flex min-w-0 flex-col gap-2">
      <h3 className="text-sm font-semibold">{t('server.logs.related.title')}</h3>
      {logs.isPending ? <LoadingState rows={2} /> : null}
      {logs.isError ? (
        <div
          role="alert"
          className="flex flex-col gap-2 rounded-md border border-destructive/40 p-3 text-sm"
        >
          <p className="font-medium">{t('server.logs.related.sourceFailedTitle')}</p>
          <p className="text-muted-foreground">{t('server.logs.related.sourceFailed')}</p>
          <Button
            className="self-start"
            size="sm"
            variant="outline"
            onClick={() => {
              void logs.refetch()
            }}
          >
            {t('common.retry')}
          </Button>
        </div>
      ) : null}
      {logs.data && !logs.isError ? (
        !logs.data.available ? (
          <p className="rounded-md border border-dashed p-3 text-sm text-muted-foreground">
            {t('server.logs.related.unavailable')}
          </p>
        ) : entries.length ? (
          <>
            <ul className="flex flex-col gap-1">
              {entries.map((entry) => (
                <li key={logKey(entry)}>
                  <details className="group rounded-md border bg-background open:bg-accent/20">
                    <LogEntrySummary entry={entry} />
                    <div className="border-t px-3 py-3">
                      <LogEntryDetails entry={entry} />
                    </div>
                  </details>
                </li>
              ))}
            </ul>
            {logs.data.limited ? (
              <p role="status" className="text-xs text-muted-foreground">
                {t('server.logs.related.olderUnavailable')}
              </p>
            ) : logs.data.hasMore ? (
              <p role="status" className="text-xs text-muted-foreground">
                {t('server.logs.related.checked')}
              </p>
            ) : null}
          </>
        ) : logs.data.hasMore || logs.data.limited ? (
          <p role="status" className="text-sm text-muted-foreground">
            {t('server.logs.related.incomplete')}
          </p>
        ) : (
          <p className="rounded-md border border-dashed p-3 text-sm text-muted-foreground">
            {t('server.logs.related.empty')}
          </p>
        )
      ) : null}
    </section>
  )
}

export function ServerLogs({ active, event }: { active: boolean; event?: LogEvent }) {
  const { t } = useI18n()
  const { eventName, context } = useLogFormat()
  const [limit, setLimit] = useState(50)
  const [trail, setTrail] = useState<string[]>([])
  const [selected, setSelected] = useState<EventEntry | null>(null)
  const detailTrigger = useRef<HTMLButtonElement | null>(null)
  const cursor = trail.at(-1)
  const logs = useQuery({
    queryKey: ['server', 'logs', event, limit, cursor],
    queryFn: () => serverLogs({ limit, cursor, event }),
    enabled: active,
    retry: false,
    refetchOnWindowFocus: false,
  })
  return (
    <section className="flex min-h-0 min-w-0 flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="text-base font-semibold">{t('server.logs.title')}</h2>
        {event ? <Badge variant="secondary">{t('server.logs.categories.' + event)}</Badge> : null}
      </div>
      <div className="flex flex-wrap items-end gap-2">
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="server-log-limit">{t('server.logs.limit')}</Label>
          <Select
            value={String(limit)}
            disabled={logs.isFetching}
            onValueChange={(value) => {
              setLimit(Number(value))
              setTrail([])
            }}
          >
            <SelectTrigger id="server-log-limit">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {[25, 50, 100].map((size) => (
                <SelectItem key={size} value={String(size)}>
                  {size}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <Button
          variant="outline"
          disabled={logs.isFetching}
          onClick={() => {
            if (trail.length) setTrail([])
            else void logs.refetch()
          }}
        >
          {t('server.logs.newest')}
        </Button>
        <span className="pb-2 text-xs text-muted-foreground">{t('server.logs.scope')}</span>
      </div>
      {logs.isPending ? <LoadingState /> : null}
      {logs.isError ? (
        <div role="alert" className="flex flex-col gap-2 text-sm">
          <p className="text-destructive">{t('server.logs.error')}</p>
          <Button
            className="self-start"
            variant="outline"
            onClick={() => {
              void logs.refetch()
            }}
          >
            {t('common.retry')}
          </Button>
        </div>
      ) : null}
      {logs.data && !logs.isError ? (
        <>
          <LocalDataTable
            key={limit + ':' + (cursor ?? 'latest')}
            data={logs.data.entries}
            rowKey={(entry) => entry.id}
            emptyMessage={t(event ? 'dashboard.details.noMatchingEvents' : 'server.logs.empty')}
            columns={[
              {
                id: 'timestamp',
                header: t('server.logs.timestamp'),
                dataType: 'date',
                cell: (entry) => (
                  <time dateTime={entry.timestamp}>{formatDateTime(entry.timestamp)}</time>
                ),
              },
              {
                id: 'level',
                header: t('server.logs.level'),
                filterLabel: (value) => t('server.logs.levels.' + value),
                cell: (entry) => (
                  <Badge variant={entry.level === 'error' ? 'destructive' : 'secondary'}>
                    {t('server.logs.levels.' + entry.level)}
                  </Badge>
                ),
              },
              {
                id: 'code',
                header: t('server.logs.event'),
                filterLabel: eventName,
                cell: (entry) => (
                  <div className="flex max-w-xs flex-col gap-1 whitespace-normal break-words">
                    <span>{eventName(entry.code)}</span>
                    {eventName(entry.code) !== entry.code ? (
                      <code className="text-xs text-muted-foreground">{entry.code}</code>
                    ) : null}
                  </div>
                ),
              },
              {
                id: 'details',
                header: t('server.logs.details'),
                accessor: (entry) =>
                  entry.details.map((field) => field.key + ' ' + field.value).join(' '),
                cell: (entry) => (
                  <span className="line-clamp-2 min-w-40 max-w-sm whitespace-normal break-words text-sm">
                    {context(entry) || '—'}
                  </span>
                ),
              },
            ]}
            renderActions={(entry) => (
              <Button
                size="sm"
                variant="outline"
                onClick={(event) => {
                  detailTrigger.current = event.currentTarget
                  setSelected(entry)
                }}
              >
                {t('common.details')}
              </Button>
            )}
          />
          {logs.data.pagination_limited ? (
            <p role="status" className="text-sm text-muted-foreground">
              {t('server.logs.paginationLimited')}
            </p>
          ) : null}
        </>
      ) : null}
      <div className="flex flex-wrap gap-2">
        <Button
          variant="outline"
          disabled={!trail.length || logs.isFetching}
          onClick={() => setTrail((current) => current.slice(0, -1))}
        >
          {t('common.previous')}
        </Button>
        <Button
          variant="outline"
          disabled={!logs.data?.next_cursor || logs.isError || logs.isFetching}
          onClick={() => {
            if (logs.data?.next_cursor) setTrail((current) => [...current, logs.data.next_cursor!])
          }}
        >
          {t('server.logs.older')}
        </Button>
      </div>
      <Dialog
        open={selected !== null}
        onOpenChange={(open) => {
          if (!open) setSelected(null)
        }}
      >
        <DialogContent
          className="max-h-[85dvh] overflow-y-auto sm:max-w-2xl"
          showCloseButton={false}
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            detailTrigger.current?.focus()
          }}
        >
          <DialogHeader>
            <DialogTitle>
              {selected ? eventName(selected.code) : t('server.logs.event')}
            </DialogTitle>
            <DialogDescription>
              {selected
                ? formatDateTime(selected.timestamp) +
                  ' · ' +
                  t('server.logs.levels.' + selected.level)
                : ''}
            </DialogDescription>
          </DialogHeader>
          {selected ? <LogEntryDetails entry={selected} /> : null}
          <DialogClose asChild>
            <Button variant="outline" className="justify-self-end">
              {t('common.close')}
            </Button>
          </DialogClose>
        </DialogContent>
      </Dialog>
    </section>
  )
}
