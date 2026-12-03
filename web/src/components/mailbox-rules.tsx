import { useState } from 'react'

import { AlertTriangle, Plus, Trash2, X } from 'lucide-react'
import { toast } from 'sonner'

import type { AutoReply, DeliveryCondition, DeliveryRules, ForwardWindow } from '@/api/endpoints'
import { queryKeys, useRules, useRulesMutations } from '@/api/queries'
import { useQueryClient } from '@tanstack/react-query'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { Textarea } from '@/components/ui/textarea'
import { ErrorState, LoadingState } from '@/components/data-state'
import { useI18n } from '@/i18n/provider'
import { formatUtcOffset, splitEntries } from '@/lib/format'

const EMPTY_RULES: DeliveryRules = {
  keep_copy: true,
  forward_to: [],
  forward_window: null,
  auto_reply: null,
}

function buildCondition(condition: DeliveryCondition): DeliveryCondition | null {
  const from = condition.from?.trim() ? condition.from.trim() : null
  const from_domain = condition.from_domain?.trim() ? condition.from_domain.trim() : null
  const subject_contains = condition.subject_contains?.trim()
    ? condition.subject_contains.trim()
    : null
  if (!from && !from_domain && !subject_contains) return null
  return { from, from_domain, subject_contains }
}

function emptyAutoReply(email: string, offset: string): AutoReply {
  return {
    subject: '',
    body: '',
    from: email,
    start_date: null,
    end_date: null,
    utc_offset: offset,
    interval_days: 0,
    extra_addresses: [],
  }
}

function RulesForm({
  accountId,
  email,
  initial,
  managed,
  foreignScript,
  foreignName,
  canManage,
  defaultOffset,
}: {
  accountId: string
  email: string
  initial: DeliveryRules
  managed: boolean
  foreignScript?: string | null
  foreignName?: string | null
  canManage: boolean
  defaultOffset: string
}) {
  const { t, formatError } = useI18n()
  const queryClient = useQueryClient()
  const { save, remove } = useRulesMutations(accountId)

  const [keepCopy, setKeepCopy] = useState(initial.keep_copy ?? true)
  const [forwardTo, setForwardTo] = useState<string[]>(initial.forward_to ?? [])
  const [forwardInput, setForwardInput] = useState('')
  const [blockedExtensions, setBlockedExtensions] = useState(() =>
    (initial.blocked_attachment_extensions ?? []).join(', '),
  )
  const [quarantineSpam, setQuarantineSpam] = useState(initial.quarantine_spam ?? false)
  const [conditionEnabled, setConditionEnabled] = useState(Boolean(initial.condition))
  const [condition, setCondition] = useState<DeliveryCondition>(
    initial.condition ?? { from: null, from_domain: null, subject_contains: null },
  )
  const [scheduleForward, setScheduleForward] = useState(Boolean(initial.forward_window))
  const [forwardWindow, setForwardWindow] = useState<ForwardWindow>(
    initial.forward_window ?? { start_date: null, end_date: null, utc_offset: defaultOffset },
  )
  const [autoReplyEnabled, setAutoReplyEnabled] = useState(Boolean(initial.auto_reply))
  const [autoReply, setAutoReply] = useState<AutoReply>(
    initial.auto_reply ?? emptyAutoReply(email, defaultOffset),
  )
  const normalizedCondition = conditionEnabled ? buildCondition(condition) : null
  const conditionMissing = conditionEnabled && normalizedCondition === null

  function addForward() {
    const address = forwardInput.trim()
    if (!address || forwardTo.includes(address)) return
    setForwardTo([...forwardTo, address])
    setForwardInput('')
  }

  function submit() {
    if (conditionMissing) return
    const rules: DeliveryRules = {
      keep_copy: keepCopy,
      forward_to: forwardTo,
      blocked_attachment_extensions: splitEntries(blockedExtensions),
      quarantine_spam: quarantineSpam,
      condition: normalizedCondition,
      forward_window: forwardTo.length > 0 && scheduleForward ? forwardWindow : null,
      auto_reply: autoReplyEnabled ? autoReply : null,
    }
    save.mutate(
      { body: rules, replaceActive: !managed },
      {
        onSuccess: () => {
          void queryClient.invalidateQueries({ queryKey: queryKeys.rules(accountId) })
          toast.success(t('rules.saved'))
        },
      },
    )
  }

  return (
    <div className="flex min-w-0 max-w-2xl flex-col gap-4">
      {!managed ? (
        <Alert variant="destructive">
          <AlertTriangle className="size-4" aria-hidden />
          <AlertTitle>{t('rules.foreignTitle')}</AlertTitle>
          <AlertDescription>
            {t('rules.foreignBody', { name: foreignName ?? '' })}
            {foreignScript ? (
              <Collapsible className="mt-2">
                <CollapsibleTrigger asChild>
                  <Button variant="outline" size="xs">
                    {t('rules.foreignScript')}
                  </Button>
                </CollapsibleTrigger>
                <CollapsibleContent>
                  <pre className="mt-2 max-h-64 overflow-auto rounded-md border bg-muted p-2 text-xs">
                    {foreignScript}
                  </pre>
                </CollapsibleContent>
              </Collapsible>
            ) : null}
          </AlertDescription>
        </Alert>
      ) : null}

      <fieldset disabled={!canManage} className="flex min-w-0 flex-col gap-4">
        <div className="flex flex-col gap-2">
          <div className="flex items-center gap-2">
            <Switch id="keep-copy" checked={keepCopy} onCheckedChange={setKeepCopy} />
            <Label htmlFor="keep-copy">{t('rules.keepCopy')}</Label>
          </div>
          <p className="text-xs text-muted-foreground">{t('rules.keepCopyHint')}</p>
        </div>

        <div className="flex flex-col gap-2">
          <Label>{t('rules.forwardTo')}</Label>
          {forwardTo.length === 0 ? (
            <p className="text-sm text-muted-foreground">{t('common.none')}</p>
          ) : (
            <ul className="flex flex-wrap gap-1.5">
              {forwardTo.map((address) => (
                <li key={address}>
                  <Button
                    type="button"
                    variant="secondary"
                    size="xs"
                    className="gap-1"
                    onClick={() => setForwardTo(forwardTo.filter((item) => item !== address))}
                  >
                    {address}
                    <X className="size-3" aria-hidden />
                  </Button>
                </li>
              ))}
            </ul>
          )}
          <form
            className="flex gap-2"
            onSubmit={(event) => {
              event.preventDefault()
              addForward()
            }}
          >
            <Input
              type="email"
              value={forwardInput}
              onChange={(event) => setForwardInput(event.target.value)}
              placeholder="forward@example.com"
              className="max-w-72"
              aria-label={t('rules.addForward')}
            />
            <Button type="submit" variant="outline" size="sm" disabled={!forwardInput.trim()}>
              <Plus className="size-4" aria-hidden />
              {t('rules.addForward')}
            </Button>
          </form>
          <p className="text-xs text-muted-foreground">{t('rules.forwardHint')}</p>
          {forwardTo.length > 0 ? (
            <div className="flex flex-col gap-3 rounded-md border p-3">
              <div className="flex items-center gap-2">
                <Switch
                  id="schedule-forward"
                  checked={scheduleForward}
                  onCheckedChange={setScheduleForward}
                />
                <Label htmlFor="schedule-forward">{t('rules.forwardWindowEnable')}</Label>
              </div>
              {scheduleForward ? (
                <div className="grid gap-3 sm:grid-cols-2">
                  <div className="flex flex-col gap-1.5">
                    <Label htmlFor="forward-start">{t('rules.startDate')}</Label>
                    <Input
                      id="forward-start"
                      type="date"
                      value={forwardWindow.start_date ?? ''}
                      onChange={(event) =>
                        setForwardWindow({
                          ...forwardWindow,
                          start_date: event.target.value || null,
                        })
                      }
                    />
                  </div>
                  <div className="flex flex-col gap-1.5">
                    <Label htmlFor="forward-end">{t('rules.endDate')}</Label>
                    <Input
                      id="forward-end"
                      type="date"
                      value={forwardWindow.end_date ?? ''}
                      onChange={(event) =>
                        setForwardWindow({ ...forwardWindow, end_date: event.target.value || null })
                      }
                    />
                  </div>
                  <p className="text-xs text-muted-foreground sm:col-span-2">
                    {t('rules.timeZoneHint', {
                      zone: formatUtcOffset(forwardWindow.utc_offset ?? defaultOffset),
                    })}
                  </p>
                  <p className="text-xs text-muted-foreground sm:col-span-2">
                    {t('rules.forwardWindowHint')}
                  </p>
                </div>
              ) : null}
            </div>
          ) : null}
        </div>

        <div className="flex flex-col gap-2">
          <div className="flex items-center gap-2">
            <Switch
              id="quarantine-spam"
              checked={quarantineSpam}
              onCheckedChange={setQuarantineSpam}
              aria-describedby="spam-quarantine-hint spam-classification-hint"
            />
            <Label htmlFor="quarantine-spam">{t('rules.quarantineSpam')}</Label>
          </div>
          <p id="spam-quarantine-hint" className="text-xs text-muted-foreground">
            {t('rules.spamQuarantineHint')}
          </p>
          <p id="spam-classification-hint" className="text-xs text-muted-foreground">
            {t('rules.spamClassificationHint')}
          </p>
        </div>

        <div className="flex flex-col gap-3 rounded-md border p-3">
          <div className="flex items-center gap-2">
            <Switch
              id="condition-enabled"
              checked={conditionEnabled}
              onCheckedChange={setConditionEnabled}
            />
            <Label htmlFor="condition-enabled">{t('rules.conditionActive')}</Label>
          </div>
          <p className="text-xs text-muted-foreground">{t('rules.conditionHint')}</p>
          {conditionEnabled ? (
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="condition-from">{t('rules.conditionFrom')}</Label>
                <Input
                  id="condition-from"
                  type="email"
                  value={condition.from ?? ''}
                  onChange={(event) =>
                    setCondition({ ...condition, from: event.target.value || null })
                  }
                  placeholder={t('rules.conditionFromPlaceholder')}
                />
              </div>
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="condition-domain">{t('rules.conditionDomain')}</Label>
                <Input
                  id="condition-domain"
                  value={condition.from_domain ?? ''}
                  onChange={(event) =>
                    setCondition({ ...condition, from_domain: event.target.value || null })
                  }
                  placeholder={t('rules.conditionDomainPlaceholder')}
                />
              </div>
              <div className="flex flex-col gap-1.5 sm:col-span-2">
                <Label htmlFor="condition-subject">{t('rules.conditionSubject')}</Label>
                <Input
                  id="condition-subject"
                  value={condition.subject_contains ?? ''}
                  onChange={(event) =>
                    setCondition({ ...condition, subject_contains: event.target.value || null })
                  }
                  placeholder={t('rules.conditionSubjectPlaceholder')}
                />
              </div>
            </div>
          ) : null}
          {conditionMissing ? (
            <p role="alert" className="text-sm text-destructive">
              {formatError({ code: 'rules.condition_empty' })}
            </p>
          ) : null}
        </div>

        <div className="flex flex-col gap-2">
          <Label htmlFor="blocked-attachment-extensions">{t('rules.attachmentExtensions')}</Label>
          <Textarea
            id="blocked-attachment-extensions"
            rows={2}
            value={blockedExtensions}
            onChange={(event) => setBlockedExtensions(event.target.value)}
            placeholder={t('rules.attachmentExtensionsPlaceholder')}
            spellCheck={false}
            autoCapitalize="none"
            aria-describedby="attachment-extensions-hint attachment-quarantine-hint"
          />
          <p id="attachment-extensions-hint" className="text-xs text-muted-foreground">
            {t('rules.attachmentExtensionsHint')}
          </p>
          <p id="attachment-quarantine-hint" className="text-xs text-muted-foreground">
            {t('rules.attachmentQuarantineHint')}
          </p>
        </div>

        <div className="flex flex-col gap-3 rounded-md border p-3">
          <div className="flex items-center gap-2">
            <Switch
              id="auto-reply"
              checked={autoReplyEnabled}
              onCheckedChange={setAutoReplyEnabled}
            />
            <Label htmlFor="auto-reply">{t('rules.autoReplyEnable')}</Label>
          </div>
          <p className="text-xs text-muted-foreground">{t('rules.autoReplySpamHint')}</p>

          {autoReplyEnabled ? (
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="flex flex-col gap-1.5 sm:col-span-2">
                <Label htmlFor="auto-subject">{t('rules.subject')}</Label>
                <Input
                  id="auto-subject"
                  value={autoReply.subject}
                  onChange={(event) => setAutoReply({ ...autoReply, subject: event.target.value })}
                />
                <p className="text-xs text-muted-foreground">{t('rules.subjectHint')}</p>
              </div>
              <div className="flex flex-col gap-1.5 sm:col-span-2">
                <Label htmlFor="auto-body">{t('rules.body')}</Label>
                <Textarea
                  id="auto-body"
                  rows={4}
                  value={autoReply.body}
                  onChange={(event) => setAutoReply({ ...autoReply, body: event.target.value })}
                />
              </div>
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="auto-from">{t('rules.from')}</Label>
                <Input
                  id="auto-from"
                  type="email"
                  value={autoReply.from ?? ''}
                  onChange={(event) => setAutoReply({ ...autoReply, from: event.target.value })}
                />
              </div>
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="auto-start">{t('rules.startDate')}</Label>
                <Input
                  id="auto-start"
                  type="date"
                  value={autoReply.start_date ?? ''}
                  onChange={(event) =>
                    setAutoReply({ ...autoReply, start_date: event.target.value || null })
                  }
                />
              </div>
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="auto-end">{t('rules.endDate')}</Label>
                <Input
                  id="auto-end"
                  type="date"
                  value={autoReply.end_date ?? ''}
                  onChange={(event) =>
                    setAutoReply({ ...autoReply, end_date: event.target.value || null })
                  }
                />
              </div>
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="auto-interval">{t('rules.intervalDays')}</Label>
                <Input
                  id="auto-interval"
                  inputMode="numeric"
                  value={String(autoReply.interval_days)}
                  onChange={(event) =>
                    setAutoReply({
                      ...autoReply,
                      interval_days: Number.parseInt(event.target.value || '0', 10) || 0,
                    })
                  }
                />
              </div>
              <p className="text-xs text-muted-foreground sm:col-span-2">
                {t('rules.timeZoneHint', {
                  zone: formatUtcOffset(autoReply.utc_offset ?? defaultOffset),
                })}
              </p>
              <div className="flex flex-col gap-1.5 sm:col-span-2">
                <Label htmlFor="auto-extra">{t('rules.extraAddresses')}</Label>
                <Textarea
                  id="auto-extra"
                  rows={2}
                  value={(autoReply.extra_addresses ?? []).join('\n')}
                  onChange={(event) =>
                    setAutoReply({
                      ...autoReply,
                      extra_addresses: splitEntries(event.target.value),
                    })
                  }
                />
              </div>
            </div>
          ) : null}
        </div>

        {save.isError ? (
          <p role="alert" className="text-sm text-destructive">
            {formatError(save.error)}
          </p>
        ) : null}

        <div className="flex flex-wrap gap-2">
          <Button
            onClick={submit}
            disabled={
              save.isPending ||
              conditionMissing ||
              (scheduleForward &&
                forwardTo.length > 0 &&
                !forwardWindow.start_date &&
                !forwardWindow.end_date)
            }
          >
            {save.isPending ? t('common.saving') : t('common.save')}
          </Button>
          <Button
            variant="outline"
            onClick={() =>
              remove.mutate(undefined, {
                onSuccess: () => toast.success(t('rules.removed')),
              })
            }
            disabled={remove.isPending}
          >
            <Trash2 className="size-4" aria-hidden />
            {t('rules.remove')}
          </Button>
        </div>
      </fieldset>
    </div>
  )
}

export function MailboxRules({
  accountId,
  email,
  canManage,
}: {
  accountId: string
  email: string
  canManage: boolean
}) {
  const { t } = useI18n()
  const rules = useRules(accountId)

  if (rules.isLoading) return <LoadingState rows={4} />
  if (rules.isError) return <ErrorState error={rules.error} onRetry={() => void rules.refetch()} />

  const view = rules.data
  if (!view) return null

  return (
    <div className="flex flex-col gap-4">
      <h2 className="text-sm font-medium">{t('rules.title')}</h2>
      <RulesForm
        canManage={canManage}
        key={JSON.stringify([accountId, view.script, view.rules, view.default_utc_offset])}
        accountId={accountId}
        email={email}
        initial={view.rules ?? EMPTY_RULES}
        managed={view.managed}
        defaultOffset={view.default_utc_offset}
        foreignScript={view.script}
        foreignName={view.other_active_script}
      />
    </div>
  )
}
