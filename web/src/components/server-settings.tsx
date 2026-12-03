import { useEffect, useState } from 'react'
import { useMutation } from '@tanstack/react-query'

import { saveServerSettings } from '@/api/endpoints'
import type { SettingsPatch, SettingsSection } from '@/api/endpoints'
import type { NumericFallback } from '@/api/generated/types.gen'
import { Checkbox } from '@/components/ui/checkbox'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { useI18n } from '@/i18n/provider'
import {
  SERVER_FIELDS,
  parseServerField,
  serverFieldValue,
  serverSettingsPatch,
} from '@/lib/server'
import type { ServerField } from '@/lib/server'

function ServerFieldInput({
  field,
  section,
  value,
  onChange,
  fallback,
  replaceComplex,
  onReplaceComplex,
}: {
  field: ServerField
  section: string
  value: string
  onChange: (value: string) => void
  fallback?: NumericFallback
  replaceComplex: boolean
  onReplaceComplex: (checked: boolean) => void
}) {
  const { t } = useI18n()
  const id = 'server-' + section + '-' + field.name
  let invalid = false
  try {
    if (!(fallback?.complex && value === '')) parseServerField(field, value)
  } catch {
    invalid = true
  }
  if (fallback?.complex && value !== '' && !replaceComplex) invalid = true
  const shared = {
    inputMode: 'numeric' as const,
    'aria-invalid': invalid,
    'aria-describedby': id + '-hint',
    autoComplete: 'off',
  }
  const hint = (
    <p id={id + '-hint'} className="text-xs text-muted-foreground">
      {t(
        field.rate
          ? 'server.rateHint'
          : field.duration
            ? 'server.durationHint'
            : 'server.integerHint',
        { minimum: field.minimum ?? 1 },
      )}
      {field.nullable ? ' ' + t('server.clearHint') : ''}
    </p>
  )
  if (field.rate) {
    const [count = '', period = ''] = value.split('/')
    return (
      <fieldset className="flex min-w-0 flex-col gap-2">
        <legend className="pb-2 text-sm font-medium">{t('server.fields.' + field.name)}</legend>
        <div className="grid min-w-0 grid-cols-2 gap-2">
          <div className="flex min-w-0 flex-col gap-1.5">
            <Label htmlFor={id + '-count'}>{t('server.rateCount')}</Label>
            <Input
              {...shared}
              id={id + '-count'}
              value={count}
              onChange={(event) => onChange(event.target.value + '/' + period)}
            />
          </div>
          <div className="flex min-w-0 flex-col gap-1.5">
            <Label htmlFor={id + '-period'}>{t('server.ratePeriod')}</Label>
            <Input
              {...shared}
              id={id + '-period'}
              value={period}
              onChange={(event) => onChange(count + '/' + event.target.value)}
            />
          </div>
        </div>
        {hint}
      </fieldset>
    )
  }
  return (
    <div className="flex min-w-0 flex-col gap-1.5">
      <Label htmlFor={id}>{t('server.fields.' + field.name)}</Label>
      <Input {...shared} id={id} value={value} onChange={(event) => onChange(event.target.value)} />
      {hint}
      {fallback?.conditional ? (
        <p className="text-xs text-muted-foreground">{t('server.conditionalHint')}</p>
      ) : null}
      {fallback?.complex ? (
        <div className="flex flex-col gap-2">
          <p className="text-xs text-muted-foreground">{t('server.complexHint')}</p>
          <div className="flex items-start gap-2">
            <Checkbox
              id={id + '-replace'}
              checked={replaceComplex}
              onCheckedChange={(checked) => onReplaceComplex(checked === true)}
            />
            <Label htmlFor={id + '-replace'} className="text-xs leading-relaxed">
              {t('server.replaceComplex')}
            </Label>
          </div>
        </div>
      ) : null}
    </div>
  )
}

type SaveStatus = 'unknown' | 'pending_reload' | 'pending_restart' | 'error'

export function ServerSettingsEditor({
  initial,
  canEdit,
  onSaved,
  reloadVersion,
  onDirtyChange,
}: {
  initial: SettingsSection
  canEdit: boolean
  onSaved: () => void
  reloadVersion: number
  onDirtyChange: (section: string, dirty: boolean) => void
}) {
  const { t } = useI18n()
  const [stored, setStored] = useState(initial)
  const [lastInitial, setLastInitial] = useState(initial)
  const [draft, setDraft] = useState<Record<string, string>>({})
  const [replacements, setReplacements] = useState<Record<string, boolean>>({})
  const [status, setStatus] = useState<SaveStatus>('unknown')
  const [lastReload, setLastReload] = useState(reloadVersion)
  if (lastInitial !== initial) {
    setLastInitial(initial)
    setStored(initial)
  }
  if (lastReload !== reloadVersion) {
    setLastReload(reloadVersion)
    if (status === 'pending_reload') setStatus('unknown')
  }
  let patch: SettingsPatch | null = null
  let invalid = false
  try {
    patch = serverSettingsPatch(stored, draft, replacements)
  } catch {
    invalid = true
  }
  const dirty = invalid || patch !== null
  useEffect(() => {
    onDirtyChange(stored.section, dirty)
  }, [stored.section, dirty, onDirtyChange])
  const save = useMutation({
    mutationFn: saveServerSettings,
    retry: false,
    onSuccess: (result) => {
      setStored(result.settings)
      setDraft({})
      setReplacements({})
      setStatus(result.activation)
      onSaved()
    },
    onError: () => setStatus('error'),
  })
  return (
    <form
      aria-label={t('server.sections.' + stored.section)}
      className="flex min-w-0 flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault()
        if (patch && !invalid && canEdit && !save.isPending) save.mutate(patch)
      }}
    >
      <div className="flex flex-col gap-1">
        <h2 className="text-base font-semibold">{t('server.sections.' + stored.section)}</h2>
        <p className="text-sm text-muted-foreground">
          {t('server.sectionHints.' + stored.section)}
        </p>
      </div>
      <fieldset
        disabled={!canEdit || save.isPending}
        className="grid min-w-0 items-start gap-4 md:grid-cols-2"
      >
        {(SERVER_FIELDS[stored.section] ?? [])
          .filter((field) => field.name in stored.changes)
          .map((field) => (
            <ServerFieldInput
              key={field.name}
              field={field}
              section={stored.section}
              value={
                draft[field.name] ??
                serverFieldValue((stored.changes as Record<string, unknown>)[field.name])
              }
              onChange={(value) => setDraft((current) => ({ ...current, [field.name]: value }))}
              fallback={
                field.fallback
                  ? (stored.changes as Record<string, NumericFallback>)[field.name]
                  : undefined
              }
              replaceComplex={replacements[field.name] ?? false}
              onReplaceComplex={(checked) =>
                setReplacements((current) => ({ ...current, [field.name]: checked }))
              }
            />
          ))}
      </fieldset>
      {invalid ? (
        <p role="alert" className="text-sm text-destructive">
          {t('server.invalidDraft')}
        </p>
      ) : null}
      <div className="flex flex-col gap-2">
        {canEdit ? (
          <div className="flex flex-wrap gap-2">
            <Button type="submit" disabled={!patch || invalid || save.isPending}>
              {t(save.isPending ? 'common.saving' : 'common.save')}
            </Button>
            {dirty ? (
              <Button
                type="button"
                variant="outline"
                disabled={save.isPending}
                onClick={() => {
                  setDraft({})
                  setReplacements({})
                  save.reset()
                }}
              >
                {t('server.discard')}
              </Button>
            ) : null}
          </div>
        ) : (
          <p className="text-sm text-muted-foreground">{t('server.readOnly')}</p>
        )}
        <p
          role={status === 'error' ? 'alert' : 'status'}
          className={
            status === 'error' ? 'text-sm text-destructive' : 'text-sm text-muted-foreground'
          }
        >
          {t('server.state.' + status)}
        </p>
      </div>
    </form>
  )
}
