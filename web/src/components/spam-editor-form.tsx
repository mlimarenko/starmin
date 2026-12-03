import { useId, useState } from 'react'
import type { ReactNode } from 'react'

import { toast } from 'sonner'

import type { SpamExpression } from '@/api/endpoints'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { Textarea } from '@/components/ui/textarea'
import { useI18n } from '@/i18n/provider'
import { editorPatch, editorValues } from '@/lib/spam-editor'
import type { SpamDraft, SpamField } from '@/lib/spam-editor'
import type { SpamDraftState } from '@/lib/use-spam-drafts'

import { SpamExpressionEditor } from './spam-expression-editor'

export function SpamEditorForm<T extends object>({
  values,
  fields,
  create = false,
  onSave,
  onSaved,
  children,
  draftState,
  columns = 1,
  stickyActions = false,
}: {
  values: T
  fields: readonly SpamField<T>[]
  create?: boolean
  onSave: (patch: Partial<T>, values: T) => Promise<unknown>
  onSaved?: () => void
  children?: ReactNode
  draftState?: SpamDraftState
  columns?: 1 | 2
  stickyActions?: boolean
}) {
  const { t, formatError } = useI18n()
  const id = useId()
  const [localDraft, setLocalDraft] = useState<SpamDraft>({})
  const draft = draftState?.value ?? localDraft
  const setDraft = draftState?.set ?? setLocalDraft
  const [pending, setPending] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const live = editorValues(values, fields)
  const current = { ...live, ...draft }
  const visible = fields.filter(
    (field) =>
      !field.when ||
      (typeof field.when.equals === 'string'
        ? current[field.when.key] === field.when.equals
        : field.when.equals.includes(String(current[field.when.key]))),
  )
  const editable = visible.filter((field) => create || !field.immutable)
  const patch = editorPatch(editable, create ? current : draft)
  const dirty =
    create || (patch === null ? Object.keys(draft).length > 0 : Object.keys(patch).length > 0)

  const set = (key: string, value: SpamDraft[string]) => {
    const next = { ...draft, [key]: value }
    if (JSON.stringify(value) === JSON.stringify(live[key])) delete next[key]
    setDraft(next)
    setProblem(null)
  }

  return (
    <form
      className="flex min-w-0 flex-col gap-4"
      onSubmit={async (event) => {
        event.preventDefault()
        if (pending || !patch || !dirty) return
        setPending(true)
        setProblem(null)
        try {
          await onSave(patch, { ...values, ...patch })
          setDraft({})
          toast.success(t(create ? 'spam.editor.created' : 'spam.editor.saved'))
          onSaved?.()
        } catch (error) {
          setProblem(formatError(error))
        } finally {
          setPending(false)
        }
      }}
    >
      {!create ? (
        <p className="text-xs text-muted-foreground">{t('spam.editor.changeHint')}</p>
      ) : null}
      <div
        className={
          columns === 2
            ? 'grid min-w-0 grid-cols-1 gap-4 sm:grid-cols-2'
            : 'flex min-w-0 flex-col gap-4'
        }
      >
        {visible.map((field) => {
          const fieldId = `${id}-${field.key}`
          const disabled = pending || (!create && field.immutable === true)
          if (field.control === 'expression')
            return (
              <SpamExpressionEditor
                key={field.key}
                label={t(field.label)}
                value={current[field.key] as SpamExpression}
                onChange={(value) => set(field.key, value)}
                disabled={disabled}
              />
            )
          return (
            <div key={field.key} className="flex min-w-0 flex-col gap-2">
              <Label htmlFor={fieldId}>{t(field.label)}</Label>
              {field.control === 'boolean' ? (
                <Switch
                  id={fieldId}
                  disabled={disabled}
                  checked={current[field.key] === true}
                  onCheckedChange={(value) => set(field.key, value)}
                />
              ) : field.control === 'select' ? (
                <select
                  id={fieldId}
                  value={String(current[field.key])}
                  disabled={disabled}
                  className="h-9 min-w-0 w-full rounded-md border border-input bg-background px-2 text-sm focus-visible:ring-2 focus-visible:ring-ring"
                  onChange={(event) => set(field.key, event.target.value)}
                >
                  {field.options.map((option) => (
                    <option key={option.value} value={option.value}>
                      {t(option.label)}
                    </option>
                  ))}
                </select>
              ) : field.control === 'strings' ? (
                <Textarea
                  id={fieldId}
                  value={String(current[field.key])}
                  disabled={disabled}
                  rows={4}
                  onChange={(event) => set(field.key, event.target.value)}
                />
              ) : (
                <Input
                  id={fieldId}
                  value={String(current[field.key])}
                  disabled={disabled}
                  type={field.control === 'number' ? 'number' : 'text'}
                  step={field.control === 'number' && field.integer && !field.scale ? 1 : 'any'}
                  min={
                    field.control === 'number' && field.min !== undefined
                      ? field.min / (field.scale ?? 1)
                      : undefined
                  }
                  max={
                    field.control === 'number' && field.max !== undefined
                      ? field.max / (field.scale ?? 1)
                      : undefined
                  }
                  onChange={(event) => set(field.key, event.target.value)}
                />
              )}
              {field.hint ? <p className="text-xs text-muted-foreground">{t(field.hint)}</p> : null}
            </div>
          )
        })}
      </div>
      {children}
      {!patch && dirty ? (
        <p role="alert" className="text-sm text-destructive">
          {t('spam.editor.invalid')}
        </p>
      ) : null}
      {problem ? (
        <p role="alert" className="text-sm text-destructive">
          {problem}
        </p>
      ) : null}
      <div
        className={`flex flex-wrap justify-end gap-2 border-t bg-background py-2${stickyActions ? ' sticky bottom-0' : ''}`}
      >
        <Button
          type="button"
          variant="outline"
          disabled={pending || !Object.keys(draft).length}
          onClick={() => {
            setDraft({})
            setProblem(null)
          }}
        >
          {t('common.cancel')}
        </Button>
        <Button type="submit" disabled={pending || !dirty || !patch}>
          {pending ? t('common.saving') : t(create ? 'spam.editor.create' : 'common.save')}
        </Button>
      </div>
    </form>
  )
}
