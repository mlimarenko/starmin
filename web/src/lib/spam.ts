/**
 * Pure helpers for the anti-spam form: the server stores durations in
 * milliseconds, the form asks for minutes.
 */

import type { SpamExpression, SpamRule, SpamRulePatch } from '@/api/endpoints'

/** The editable metadata catalogue is independent of the lossy native read projection. */
export const ruleEditorFields = [
  { key: 'description', label: 'spam.rules.description', control: 'nullable-text' },
  { key: 'priority', label: 'spam.rules.priority', control: 'integer', min: -99999, max: 99999 },
  { key: 'enable', label: 'spam.rules.enabled', control: 'boolean' },
] as const satisfies ReadonlyArray<{
  key: keyof SpamRulePatch
  label: string
  control: string
  min?: number
  max?: number
}>

export interface RuleDraft {
  description: string
  priority: string
  enable: boolean
  condition: SpamExpression | null
}

export function ruleDraft(rule: SpamRule): RuleDraft {
  return {
    description: rule.description ?? '',
    priority: String(rule.priority),
    enable: rule.enable,
    condition: rule.condition ?? null,
  }
}

/** Only changed properties are submitted; an empty description clears the nullable property. */
export function rulePatch(rule: SpamRule, draft: Partial<RuleDraft>): SpamRulePatch | null {
  const values = { ...ruleDraft(rule), ...draft }
  const priority = Number(values.priority)
  if (
    !values.priority.trim() ||
    !Number.isInteger(priority) ||
    priority < -99999 ||
    priority > 99999
  )
    return null
  const patch: SpamRulePatch = {}
  if (draft.description !== undefined && draft.description !== (rule.description ?? ''))
    patch.description = draft.description || null
  if (draft.priority !== undefined && priority !== rule.priority) patch.priority = priority
  if (draft.enable !== undefined && draft.enable !== rule.enable) patch.enable = draft.enable
  if (draft.condition !== undefined && draft.condition !== null) {
    if (!validExpression(draft.condition)) return null
    if (!sameExpression(draft.condition, rule.condition ?? null)) patch.condition = draft.condition
  }
  if (draft.condition === null && rule.condition != null) return null
  return patch
}

export function validExpression(value: SpamExpression): boolean {
  const valid = (text: string) =>
    text.trim() !== '' && !text.includes('\0') && new TextEncoder().encode(text).length <= 8192
  return (
    value.branches.length <= 64 &&
    valid(value.otherwise) &&
    value.branches.every((branch) => valid(branch.condition) && valid(branch.value))
  )
}

function sameExpression(left: SpamExpression, right: SpamExpression | null): boolean {
  return (
    right !== null &&
    left.otherwise === right.otherwise &&
    left.branches.length === right.branches.length &&
    left.branches.every(
      (branch, index) =>
        branch.condition === right.branches[index].condition &&
        branch.value === right.branches[index].value,
    )
  )
}

/**
 * Parse a minutes text field into milliseconds.
 *
 * - `null` — the field is empty: grey-listing is disabled.
 * - `undefined` — the value is not a positive number.
 */
export function parseMinutesToMs(input: string): number | null | undefined {
  const trimmed = input.trim()
  if (trimmed === '') return null
  const minutes = Number(trimmed)
  if (!Number.isFinite(minutes) || minutes <= 0) return undefined
  const milliseconds = Math.round(minutes * 60_000)
  return Number.isSafeInteger(milliseconds) && milliseconds > 0 ? milliseconds : undefined
}

/** Render a stored millisecond duration as minutes; absent is empty. */
export function formatMsAsMinutes(ms: number | null | undefined): string {
  if (ms === null || ms === undefined) return ''
  return String(ms / 60_000)
}

/** Parse an explicit native score; zero is valid, missing text is not a score. */
export function parseSpamScore(value: string): number | null {
  if (value.trim() === '') return null
  const parsed = Number(value)
  return Number.isFinite(parsed) && parsed >= -100 && parsed <= 100 ? parsed : null
}
