import { useId } from 'react'

import { ArrowDown, ArrowUp, Plus, Trash2 } from 'lucide-react'

import type { SpamExpression } from '@/api/endpoints'
import { Button } from '@/components/ui/button'
import { Label } from '@/components/ui/label'
import { Textarea } from '@/components/ui/textarea'
import { useI18n } from '@/i18n/provider'

/** Native expressions are data: keep their order and text, and let Stalwart compile them. */
export function SpamExpressionEditor({
  value,
  onChange,
  label,
  disabled = false,
}: {
  value: SpamExpression
  onChange: (value: SpamExpression) => void
  label: string
  disabled?: boolean
}) {
  const { t } = useI18n()
  const id = useId()

  function move(index: number, offset: number) {
    const branches = [...value.branches]
    const target = index + offset
    if (target < 0 || target >= branches.length) return
    ;[branches[index], branches[target]] = [branches[target], branches[index]]
    onChange({ ...value, branches })
  }

  return (
    <fieldset disabled={disabled} className="flex min-w-0 flex-col gap-4 rounded-md border p-4">
      <legend className="px-1 text-sm font-medium">{label}</legend>
      <p id={`${id}-hint`} className="text-xs text-muted-foreground">
        {t('spam.editor.expressionHint')}
      </p>
      {value.branches.map((branch, index) => (
        <div key={index} className="flex min-w-0 flex-col gap-2 rounded-md bg-muted/40 p-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium">
              {t('spam.editor.branch', { count: index + 1 })}
            </span>
            <div className="flex gap-1">
              <Button
                type="button"
                variant="ghost"
                size="icon"
                disabled={disabled || index === 0}
                aria-label={t('spam.editor.moveUp', { count: index + 1 })}
                onClick={() => move(index, -1)}
              >
                <ArrowUp className="size-4" aria-hidden />
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="icon"
                disabled={disabled || index === value.branches.length - 1}
                aria-label={t('spam.editor.moveDown', { count: index + 1 })}
                onClick={() => move(index, 1)}
              >
                <ArrowDown className="size-4" aria-hidden />
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="icon"
                disabled={disabled}
                aria-label={t('spam.editor.removeBranch', { count: index + 1 })}
                onClick={() =>
                  onChange({
                    ...value,
                    branches: value.branches.filter((_, current) => current !== index),
                  })
                }
              >
                <Trash2 className="size-4" aria-hidden />
              </Button>
            </div>
          </div>
          <Label htmlFor={`${id}-${index}-if`}>{t('spam.editor.if')}</Label>
          <Textarea
            id={`${id}-${index}-if`}
            value={branch.condition}
            spellCheck={false}
            autoCapitalize="off"
            maxLength={8192}
            rows={2}
            aria-describedby={`${id}-hint`}
            className="min-w-0 font-mono text-sm"
            onChange={(event) =>
              onChange({
                ...value,
                branches: value.branches.map((current, position) =>
                  position === index ? { ...current, condition: event.target.value } : current,
                ),
              })
            }
          />
          <Label htmlFor={`${id}-${index}-then`}>{t('spam.editor.then')}</Label>
          <Textarea
            id={`${id}-${index}-then`}
            value={branch.value}
            spellCheck={false}
            autoCapitalize="off"
            maxLength={8192}
            rows={2}
            className="min-w-0 font-mono text-sm"
            onChange={(event) =>
              onChange({
                ...value,
                branches: value.branches.map((current, position) =>
                  position === index ? { ...current, value: event.target.value } : current,
                ),
              })
            }
          />
        </div>
      ))}
      <Button
        type="button"
        variant="outline"
        className="self-start"
        disabled={disabled || value.branches.length >= 64}
        onClick={() =>
          onChange({ ...value, branches: [...value.branches, { condition: '', value: '' }] })
        }
      >
        <Plus className="size-4" aria-hidden />
        {t('spam.editor.addBranch')}
      </Button>
      <div className="flex flex-col gap-2">
        <Label htmlFor={`${id}-otherwise`}>{t('spam.expression.otherwise')}</Label>
        <Textarea
          id={`${id}-otherwise`}
          value={value.otherwise}
          spellCheck={false}
          autoCapitalize="off"
          maxLength={8192}
          rows={2}
          className="min-w-0 font-mono text-sm"
          onChange={(event) => onChange({ ...value, otherwise: event.target.value })}
        />
      </div>
    </fieldset>
  )
}
