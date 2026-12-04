import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import {
  createServerEventLevel,
  deleteServerEventLevel,
  serverTelemetry,
  updateServerEventLevel,
  updateServerTracer,
} from '@/api/endpoints'
import type {
  EventLevel,
  EventTracingView,
  LogLevel,
  PrometheusView,
  SourceState,
  TelemetrySaveResult,
  TelemetryView,
  TracerView,
} from '@/api/endpoints'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { useI18n } from '@/i18n/provider'
import { validEventName } from '@/lib/server'

const LEVELS: readonly LogLevel[] = ['error', 'warn', 'info', 'debug', 'trace']

function observedLabel(state: SourceState, t: ReturnType<typeof useI18n>['t']) {
  switch (state.state) {
    case 'ok':
      return t('server.telemetry.observed.ok')
    case 'unavailable':
      return t('dashboard.source.unavailable', { reason: state.reason })
    case 'auth_failed':
      return t('dashboard.source.authFailed')
    case 'disabled':
      return t('dashboard.source.disabled')
  }
}

function TracerRow({
  tracer,
  canEdit,
  onSaved,
}: {
  tracer: TracerView
  canEdit: boolean
  onSaved: (result: TelemetrySaveResult) => void
}) {
  const { t } = useI18n()
  const [draft, setDraft] = useState<{ level: LogLevel; enabled: boolean } | null>(null)
  const level = draft?.level ?? tracer.level
  const enabled = draft?.enabled ?? tracer.enabled
  const dirty = draft !== null && (level !== tracer.level || enabled !== tracer.enabled)
  const save = useMutation({
    mutationFn: () => updateServerTracer(tracer.id, { level, enable: enabled }),
    retry: false,
    onSuccess: (result) => {
      setDraft(null)
      onSaved(result)
    },
  })
  return (
    <div className="flex min-w-0 flex-col gap-3 py-4 first:pt-0">
      <div className="flex min-w-0 flex-col gap-1 sm:flex-row sm:items-start sm:justify-between sm:gap-4">
        <div className="flex min-w-0 flex-col gap-1">
          <h3 className="text-sm font-medium">{t('server.telemetry.kinds.' + tracer.kind)}</h3>
          <p className="text-xs text-muted-foreground">
            {t('server.telemetry.tracerId')}: <code className="break-all">{tracer.id}</code>
          </p>
        </div>
        <span className="text-sm text-muted-foreground">
          {t(
            tracer.eventsPolicy === 'include'
              ? 'server.telemetry.policy.include'
              : 'server.telemetry.policy.exclude',
          )}
          {tracer.lossy ? ' · ' + t('server.telemetry.lossy') : ''}
        </span>
      </div>
      <div className="grid min-w-0 items-end gap-4 sm:grid-cols-[minmax(0,1fr)_auto]">
        <div className="flex min-w-0 flex-col gap-1.5">
          <Label htmlFor={'telemetry-level-' + tracer.id}>{t('server.telemetry.level')}</Label>
          <Select
            value={level}
            onValueChange={(value) => setDraft({ level: value as LogLevel, enabled })}
          >
            <SelectTrigger id={'telemetry-level-' + tracer.id} disabled={!canEdit}>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {LEVELS.map((value) => (
                <SelectItem key={value} value={value}>
                  {t('server.telemetry.levels.' + value)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <div className="flex items-start gap-2">
            <Checkbox
              id={'telemetry-enable-' + tracer.id}
              checked={enabled}
              disabled={!canEdit}
              onCheckedChange={(checked) => setDraft({ level, enabled: checked === true })}
            />
            <Label htmlFor={'telemetry-enable-' + tracer.id} className="text-sm leading-relaxed">
              {t('server.telemetry.enabled')}
            </Label>
          </div>
        </div>
        <Button
          type="button"
          variant="outline"
          disabled={!canEdit || !dirty || save.isPending}
          onClick={() => save.mutate()}
        >
          {t(save.isPending ? 'common.saving' : 'common.save')}
        </Button>
      </div>
      {save.isError ? (
        <p role="alert" className="text-sm text-destructive">
          {t('server.state.error')}
        </p>
      ) : save.isSuccess ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t('server.state.pending_reload')}
        </p>
      ) : null}
    </div>
  )
}

const EVENT_LEVELS: readonly EventLevel[] = ['disable', 'error', 'warn', 'info', 'debug', 'trace']

function EventLevelRow({
  entry,
  canEdit,
  onSaved,
}: {
  entry: EventTracingView
  canEdit: boolean
  onSaved: (result: TelemetrySaveResult) => void
}) {
  const { t } = useI18n()
  const [draft, setDraft] = useState<EventLevel | null>(null)
  const level = draft ?? entry.level
  const dirty = draft !== null && draft !== entry.level
  const update = useMutation({
    mutationFn: () => updateServerEventLevel(entry.id, { level }),
    retry: false,
    onSuccess: (result) => {
      setDraft(null)
      onSaved(result)
    },
  })
  const remove = useMutation({
    mutationFn: () => deleteServerEventLevel(entry.id),
    retry: false,
    onSuccess: onSaved,
  })
  return (
    <div className="flex min-w-0 flex-col gap-2 py-3 sm:flex-row sm:items-center sm:gap-4">
      <code className="min-w-0 flex-1 break-all text-sm">{entry.event}</code>
      <Select value={level} onValueChange={(value) => setDraft(value as EventLevel)}>
        <SelectTrigger className="w-full sm:w-36" disabled={!canEdit} aria-label={entry.event}>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {EVENT_LEVELS.map((value) => (
            <SelectItem key={value} value={value}>
              {t('server.telemetry.levels.' + value)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <div className="flex shrink-0 gap-2">
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={!canEdit || !dirty || update.isPending}
          onClick={() => update.mutate()}
        >
          {t(update.isPending ? 'common.saving' : 'common.save')}
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          disabled={!canEdit || remove.isPending}
          onClick={() => remove.mutate()}
        >
          {t('server.telemetry.eventLevels.remove')}
        </Button>
      </div>
      {update.isError || remove.isError ? (
        <p role="alert" className="text-sm text-destructive">
          {t('server.state.error')}
        </p>
      ) : update.isSuccess || remove.isSuccess ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t('server.state.pending_reload')}
        </p>
      ) : null}
    </div>
  )
}

function EventLevelCreate({
  canEdit,
  onSaved,
}: {
  canEdit: boolean
  onSaved: (result: TelemetrySaveResult) => void
}) {
  const { t, formatError } = useI18n()
  const [event, setEvent] = useState('')
  const [level, setLevel] = useState<EventLevel>('info')
  const valid = validEventName(event)
  const create = useMutation({
    mutationFn: () => createServerEventLevel({ event, level }),
    retry: false,
    onSuccess: (result) => {
      setEvent('')
      setLevel('info')
      onSaved(result)
    },
  })
  return (
    <form
      className="flex min-w-0 flex-col gap-2 sm:flex-row sm:items-end sm:gap-3"
      onSubmit={(submit) => {
        submit.preventDefault()
        if (valid && canEdit && !create.isPending) create.mutate()
      }}
    >
      <div className="flex min-w-0 flex-1 flex-col gap-1.5">
        <Label htmlFor="event-level-name">{t('server.telemetry.eventLevels.event')}</Label>
        <Input
          id="event-level-name"
          value={event}
          autoComplete="off"
          spellCheck={false}
          maxLength={50}
          placeholder="auth.failed"
          aria-invalid={event !== '' && !valid}
          onChange={(change) => setEvent(change.target.value)}
        />
        <p className="text-xs text-muted-foreground">{t('server.telemetry.eventLevels.hint')}</p>
      </div>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="event-level-level">{t('server.telemetry.eventLevels.level')}</Label>
        <Select value={level} onValueChange={(value) => setLevel(value as EventLevel)}>
          <SelectTrigger id="event-level-level" className="w-full sm:w-36">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {EVENT_LEVELS.map((value) => (
              <SelectItem key={value} value={value}>
                {t('server.telemetry.levels.' + value)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <Button
        type="submit"
        variant="outline"
        className="h-auto self-start whitespace-normal py-2 sm:self-end"
        disabled={!canEdit || !valid || create.isPending}
      >
        {t(create.isPending ? 'common.saving' : 'server.telemetry.eventLevels.add')}
      </Button>
      {create.isError ? (
        <p role="alert" className="text-sm text-destructive">
          {formatError(create.error)}
        </p>
      ) : null}
    </form>
  )
}

function EventLevelsSection({
  levels,
  canEdit,
  onSaved,
}: {
  levels: EventTracingView[]
  canEdit: boolean
  onSaved: (result: TelemetrySaveResult) => void
}) {
  const { t } = useI18n()
  return (
    <section className="flex min-w-0 flex-col gap-3 border-t pt-4">
      <div className="flex flex-col gap-1">
        <h3 className="text-sm font-medium">{t('server.telemetry.eventLevels.title')}</h3>
        <p className="text-sm text-muted-foreground">
          {t('server.telemetry.eventLevels.description')}
        </p>
      </div>
      {canEdit ? <EventLevelCreate canEdit={canEdit} onSaved={onSaved} /> : null}
      {levels.length ? (
        <div className="flex min-w-0 flex-col divide-y">
          {levels.map((entry) => (
            <EventLevelRow key={entry.id} entry={entry} canEdit={canEdit} onSaved={onSaved} />
          ))}
        </div>
      ) : (
        <p className="text-sm text-muted-foreground">{t('server.telemetry.eventLevels.empty')}</p>
      )}
    </section>
  )
}

function PrometheusPanel({ prometheus }: { prometheus: PrometheusView }) {
  const { t } = useI18n()
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <div className="flex min-w-0 flex-col gap-1 sm:flex-row sm:items-start sm:justify-between sm:gap-4">
        <div className="flex min-w-0 flex-col gap-1">
          <h3 className="text-sm font-medium">{t('server.telemetry.prometheus.title')}</h3>
          <p className="text-sm text-muted-foreground">
            {t(
              prometheus.enabled
                ? 'server.telemetry.prometheus.configuredEnabled'
                : 'server.telemetry.prometheus.configuredDisabled',
            )}
            {prometheus.authenticationConfigured
              ? ' ' + t('server.telemetry.prometheus.authConfigured')
              : ''}
          </p>
        </div>
        <span className="text-sm">
          {t('server.telemetry.observed.label')}: {observedLabel(prometheus.observed, t)}
        </span>
      </div>
      <dl className="grid min-w-0 gap-2 text-sm sm:grid-cols-2">
        <div className="flex min-w-0 gap-2">
          <dt className="text-muted-foreground">{t('server.telemetry.serviceName')}</dt>
          <dd className="break-all">{prometheus.serviceName}</dd>
        </div>
        <div className="flex min-w-0 gap-2">
          <dt className="text-muted-foreground">{t('server.telemetry.metricsPolicy')}</dt>
          <dd>
            {t(
              prometheus.metricsPolicy === 'include'
                ? 'server.telemetry.policy.include'
                : 'server.telemetry.policy.exclude',
            )}
          </dd>
        </div>
      </dl>
      <p className="text-sm text-muted-foreground">{t('server.telemetry.prometheus.readOnly')}</p>
    </div>
  )
}

export function ServerTelemetry({
  canEdit,
  reloadVersion,
}: {
  canEdit: boolean
  reloadVersion: number
}) {
  const { t } = useI18n()
  const queryClient = useQueryClient()
  const queryKey = ['server', 'telemetry', reloadVersion] as const
  const telemetry = useQuery({
    queryKey,
    queryFn: serverTelemetry,
    retry: false,
  })
  const onSaved = (result: TelemetrySaveResult) => {
    queryClient.setQueryData<TelemetryView>(queryKey, result.telemetry)
  }
  return (
    <section className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h2 className="text-base font-semibold">{t('server.telemetry.title')}</h2>
        <p className="text-sm text-muted-foreground">{t('server.telemetry.hint')}</p>
      </div>
      {telemetry.isPending ? (
        <p role="status" className="text-sm text-muted-foreground">
          {t('common.loading')}
        </p>
      ) : telemetry.isError ? (
        <p role="alert" className="text-sm text-destructive">
          {t('server.telemetry.readError')}
        </p>
      ) : telemetry.data?.tracers.length ? (
        <div className="flex min-w-0 flex-col divide-y">
          {telemetry.data.tracers.map((tracer) => (
            <TracerRow key={tracer.id} tracer={tracer} canEdit={canEdit} onSaved={onSaved} />
          ))}
        </div>
      ) : (
        <p className="text-sm text-muted-foreground">{t('server.telemetry.noTracers')}</p>
      )}
      {telemetry.data ? (
        <EventLevelsSection
          levels={telemetry.data.eventLevels}
          canEdit={canEdit}
          onSaved={onSaved}
        />
      ) : null}
      {telemetry.data ? (
        <div className="border-t pt-4">
          <PrometheusPanel prometheus={telemetry.data.prometheus} />
        </div>
      ) : null}
      <p className="text-xs text-muted-foreground">{t('server.telemetry.activationHint')}</p>
      {!canEdit ? <p className="text-sm text-muted-foreground">{t('server.readOnly')}</p> : null}
    </section>
  )
}
