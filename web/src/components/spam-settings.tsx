import { useState } from 'react'

import { toast } from 'sonner'

import type { SpamRule, SpamSettings, SpamSettingsView } from '@/api/endpoints'
import { usePatchSpamRule, useSaveSpamSettings } from '@/api/queries'
import { SpamExpressionEditor } from '@/components/spam-expression-editor'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { useI18n } from '@/i18n/provider'
import { formatMsAsMinutes, parseMinutesToMs, parseSpamScore } from '@/lib/spam'
import { ruleDraft, ruleEditorFields, rulePatch } from '@/lib/spam'
import type { RuleDraft } from '@/lib/spam'

export function SpamRuleForm({
  rule,
  draft,
  onDraft,
  onSaved,
}: {
  rule: SpamRule
  draft: Partial<RuleDraft>
  onDraft: (draft: Partial<RuleDraft>) => void
  onSaved: (rule: SpamRule) => void
}) {
  const { t, formatError } = useI18n()
  const save = usePatchSpamRule()
  const [problem, setProblem] = useState<string | null>(null)
  const patch = rulePatch(rule, draft)
  const values = { ...ruleDraft(rule), ...draft }
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault()
        if (!patch || !Object.keys(patch).length || save.isPending) return
        setProblem(null)
        save.mutate(
          { id: rule.id, body: patch },
          {
            onSuccess: (fresh) => {
              onDraft({})
              onSaved(fresh)
              toast.success(t('spam.rules.saved'))
            },
            onError: (error) => setProblem(formatError(error)),
          },
        )
      }}
    >
      <p className="text-xs text-muted-foreground">{t('spam.rules.refreshWarning')}</p>
      {ruleEditorFields.map((field) => {
        const id = `spam-rule-${field.key}`
        return (
          <div key={field.key} className="flex flex-col gap-1.5">
            <Label htmlFor={id}>{t(field.label)}</Label>
            {field.control === 'boolean' ? (
              <Switch
                id={id}
                checked={values.enable}
                disabled={save.isPending}
                onCheckedChange={(enable) => onDraft({ ...draft, enable })}
              />
            ) : (
              <Input
                id={id}
                value={values[field.key]}
                disabled={save.isPending}
                type={field.control === 'integer' ? 'number' : 'text'}
                min={field.control === 'integer' ? field.min : undefined}
                max={field.control === 'integer' ? field.max : undefined}
                step={field.control === 'integer' ? 1 : undefined}
                onChange={(event) => onDraft({ ...draft, [field.key]: event.target.value })}
              />
            )}
          </div>
        )
      })}
      <SpamExpressionEditor
        label={t('spam.rules.condition')}
        value={values.condition ?? { branches: [], otherwise: 'false' }}
        onChange={(condition) => onDraft({ ...draft, condition })}
        disabled={save.isPending}
      />
      {!patch ? (
        <p role="alert" className="text-sm text-destructive">
          {t('spam.editor.invalid')}
        </p>
      ) : null}
      {problem ? (
        <p role="alert" className="text-sm text-destructive">
          {problem}
        </p>
      ) : null}
      <div className="flex justify-end gap-2">
        <Button
          type="button"
          variant="outline"
          disabled={save.isPending}
          onClick={() => {
            onDraft({})
            setProblem(null)
          }}
        >
          {t('common.cancel')}
        </Button>
        <Button type="submit" disabled={save.isPending || !patch || !Object.keys(patch).length}>
          {save.isPending ? t('common.saving') : t('common.save')}
        </Button>
      </div>
    </form>
  )
}

interface Draft {
  enable: boolean
  trustContacts: boolean
  trustReplies: boolean
  greylist: string
  scoreSpam: string
  scoreReject: string
  scoreDiscard: string
  rulesUrl: string
}

function draftOf(settings: SpamSettings): Draft {
  return {
    enable: settings.enable,
    trustContacts: settings.trust_contacts,
    trustReplies: settings.trust_replies,
    greylist: formatMsAsMinutes(settings.greylist_for_ms),
    scoreSpam: String(settings.score_spam),
    scoreReject: String(settings.score_reject),
    scoreDiscard: String(settings.score_discard),
    rulesUrl: settings.spam_filter_rules_url ?? '',
  }
}

export function SpamSettingsForm({ view, canEdit }: { view: SpamSettingsView; canEdit: boolean }) {
  const { t, formatError } = useI18n()
  const save = useSaveSpamSettings()
  const [draft, setDraft] = useState<Draft>(() => draftOf(view.settings ?? view.native_defaults))
  const [problem, setProblem] = useState<string | null>(null)

  const set = <K extends keyof Draft>(key: K, value: Draft[K]) =>
    setDraft((prev) => ({ ...prev, [key]: value }))

  const submit = () => {
    const greylistFor = parseMinutesToMs(draft.greylist)
    if (greylistFor === undefined) {
      setProblem(formatError({ code: 'spam.greylist_duration' }))
      return
    }
    const spam = parseSpamScore(draft.scoreSpam)
    const reject = parseSpamScore(draft.scoreReject)
    const discard = parseSpamScore(draft.scoreDiscard)
    if (spam === null || reject === null || discard === null) {
      setProblem(formatError({ code: 'spam.score_range' }))
      return
    }
    setProblem(null)
    save.mutate(
      {
        enable: draft.enable,
        trust_contacts: draft.trustContacts,
        trust_replies: draft.trustReplies,
        greylist_for_ms: greylistFor,
        score_spam: spam,
        score_reject: reject,
        score_discard: discard,
        spam_filter_rules_url: draft.rulesUrl.trim() === '' ? null : draft.rulesUrl.trim(),
      },
      {
        onSuccess: (updated) => {
          setDraft(draftOf(updated.settings ?? updated.native_defaults))
          toast.success(t('spam.settings.saved'))
        },
        onError: (error) => toast.error(formatError(error)),
      },
    )
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t('spam.settings.title')}</CardTitle>
      </CardHeader>
      <CardContent className="flex flex-col gap-4">
        {!canEdit ? (
          <p className="text-sm text-muted-foreground">{t('spam.readOnlyHint')}</p>
        ) : null}
        {!view.configured ? (
          <p className="text-sm text-muted-foreground">{t('spam.settings.notConfigured')}</p>
        ) : null}
        <div className="grid gap-4 sm:grid-cols-2">
          <label className="flex items-center justify-between gap-3 text-sm font-medium">
            {t('spam.settings.enable')}
            <Switch
              checked={draft.enable}
              disabled={!canEdit}
              onCheckedChange={(value) => set('enable', value)}
            />
          </label>
          <label className="flex items-center justify-between gap-3 text-sm font-medium">
            {t('spam.settings.trustContacts')}
            <Switch
              checked={draft.trustContacts}
              disabled={!canEdit}
              onCheckedChange={(value) => set('trustContacts', value)}
            />
          </label>
          <label className="flex items-center justify-between gap-3 text-sm font-medium">
            {t('spam.settings.trustReplies')}
            <Switch
              checked={draft.trustReplies}
              disabled={!canEdit}
              onCheckedChange={(value) => set('trustReplies', value)}
            />
          </label>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="spam-greylist">{t('spam.settings.greylist')}</Label>
            <Input
              id="spam-greylist"
              inputMode="decimal"
              value={draft.greylist}
              disabled={!canEdit}
              onChange={(event) => set('greylist', event.target.value)}
            />
            <p className="text-xs text-muted-foreground">{t('spam.settings.greylistHint')}</p>
          </div>
          {(
            [
              ['scoreSpam', 'spam.settings.scoreSpam'],
              ['scoreReject', 'spam.settings.scoreReject'],
              ['scoreDiscard', 'spam.settings.scoreDiscard'],
            ] as const
          ).map(([key, label]) => (
            <div key={key} className="flex flex-col gap-1.5">
              <Label htmlFor={`spam-${key}`}>{t(label)}</Label>
              <Input
                id={`spam-${key}`}
                inputMode="decimal"
                value={draft[key]}
                disabled={!canEdit}
                onChange={(event) => set(key, event.target.value)}
              />
            </div>
          ))}
          <div className="flex flex-col gap-1.5 sm:col-span-2">
            <Label htmlFor="spam-rules-url">{t('spam.settings.rulesUrl')}</Label>
            <Input
              id="spam-rules-url"
              type="url"
              value={draft.rulesUrl}
              disabled={!canEdit}
              onChange={(event) => set('rulesUrl', event.target.value)}
            />
            <p className="text-xs text-muted-foreground">{t('spam.settings.rulesUrlHint')}</p>
          </div>
        </div>
        <p className="text-xs text-muted-foreground">{t('spam.settings.scoreHint')}</p>
        {problem ? (
          <p role="alert" className="text-sm text-destructive">
            {problem}
          </p>
        ) : null}
        {canEdit ? (
          <div className="flex justify-end">
            <Button onClick={submit} disabled={save.isPending}>
              {save.isPending ? t('common.saving') : t('common.save')}
            </Button>
          </div>
        ) : null}
      </CardContent>
    </Card>
  )
}
