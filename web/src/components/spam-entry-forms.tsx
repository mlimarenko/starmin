import * as api from '@/api/endpoints'
import { useSpamMutation } from '@/api/queries'
import { SpamEditorForm } from '@/components/spam-editor-form'
import type { SpamField } from '@/lib/spam-editor'
import type { SpamDraftState } from '@/lib/use-spam-drafts'

const kindOptions = ['Any', 'Url', 'Domain', 'Email', 'Ip', 'Header', 'Body'].map((kind) => ({
  value: kind,
  label: `spam.rules.kinds.${kind}`,
}))

const ruleFields = [
  { key: 'name', label: 'spam.rules.name', control: 'text', maxLength: 256, immutable: true },
  {
    key: 'kind',
    label: 'spam.rules.kind',
    control: 'select',
    options: kindOptions,
    immutable: true,
  },
  { key: 'description', label: 'spam.rules.description', control: 'nullable-text' },
  {
    key: 'priority',
    label: 'spam.rules.priority',
    control: 'number',
    min: -99999,
    max: 99999,
    integer: true,
  },
  { key: 'enable', label: 'spam.rules.enabled', control: 'boolean' },
  { key: 'condition', label: 'spam.rules.condition', control: 'expression' },
] as const satisfies readonly SpamField<api.SpamRuleCreate>[]

const newRule: api.SpamRuleCreate = {
  name: '',
  kind: 'Any',
  description: null,
  priority: 500,
  enable: false,
  condition: { branches: [], otherwise: 'false' },
}

export function SpamRuleCreateForm({
  onSaved,
  draftState,
}: {
  onSaved: () => void
  draftState?: SpamDraftState
}) {
  const save = useSpamMutation(api.createSpamRule)
  return (
    <SpamEditorForm
      values={newRule}
      fields={ruleFields}
      stickyActions
      draftState={draftState}
      create
      onSave={(_patch, values) => save.mutateAsync(values)}
      onSaved={onSaved}
    />
  )
}

const tagFields = [
  {
    key: 'tag',
    label: 'spam.tags.tag',
    control: 'text',
    maxLength: 255,
    hint: 'spam.editor.tagRenameHint',
  },
  {
    key: 'kind',
    label: 'spam.tags.kind',
    control: 'select',
    options: ['Score', 'Reject', 'Discard'].map((kind) => ({
      value: kind,
      label: `spam.tags.kinds.${kind}`,
    })),
  },
  {
    key: 'score',
    label: 'spam.tags.score',
    control: 'number',
    min: -999999,
    max: 999999,
    when: { key: 'kind', equals: 'Score' },
  },
] as const satisfies readonly SpamField<api.SpamTagCreate>[]

export function SpamTagForm({
  entry,
  onSaved,
  draftState,
}: {
  entry?: api.SpamTag
  onSaved?: () => void
  draftState?: SpamDraftState
}) {
  const create = useSpamMutation(api.createSpamTag)
  const update = useSpamMutation((patch: api.SpamTagPatch) => api.patchSpamTag(entry!.id, patch))
  if (entry && !['Score', 'Reject', 'Discard'].includes(entry.kind)) return null
  const values: api.SpamTagCreate = entry
    ? { tag: entry.tag, kind: entry.kind as api.SpamTagCreate['kind'], score: entry.score }
    : { tag: '', kind: 'Score', score: 0 }
  return (
    <SpamEditorForm
      values={values}
      fields={tagFields}
      stickyActions
      draftState={draftState}
      create={!entry}
      onSave={(patch, current) => {
        if (!entry)
          return create.mutateAsync({
            ...current,
            score: current.kind === 'Score' ? current.score : null,
          })
        // The native variant switch clears an obsolete score. Null is not a native score.
        const { score, ...other } = patch
        const body: api.SpamTagPatch = { ...other }
        if (current.kind === 'Score' && (score != null || patch.kind !== undefined)) {
          body.score = score ?? current.score ?? 0
        }
        return update.mutateAsync(body)
      }}
      onSaved={onSaved}
    />
  )
}

const dnsblFields = [
  { key: 'name', label: 'spam.dnsbl.server', control: 'text', maxLength: 256, immutable: true },
  {
    key: 'kind',
    label: 'spam.rules.kind',
    control: 'select',
    options: kindOptions,
    immutable: true,
  },
  { key: 'description', label: 'spam.rules.description', control: 'nullable-text' },
  { key: 'enable', label: 'spam.rules.enabled', control: 'boolean' },
  { key: 'zone', label: 'spam.dnsbl.zone', control: 'expression' },
  { key: 'tag', label: 'spam.dnsbl.tag', control: 'expression' },
] as const satisfies readonly SpamField<api.DnsblServerCreate>[]

export function SpamDnsblServerForm({
  entry,
  onSaved,
  draftState,
}: {
  entry?: api.DnsblView['servers'][number]
  onSaved?: () => void
  draftState?: SpamDraftState
}) {
  const create = useSpamMutation(api.createSpamDnsblServer)
  const update = useSpamMutation((patch: api.DnsblServerPatch) =>
    api.patchSpamDnsblServer(entry!.id, patch),
  )
  if (entry && !kindOptions.some((option) => option.value === entry.kind)) return null
  const values: api.DnsblServerCreate = {
    name: entry?.name ?? '',
    kind: (entry?.kind ?? 'Ip') as api.DnsblServerCreate['kind'],
    description: entry?.description ?? null,
    enable: entry?.enable ?? false,
    zone: entry?.zone ?? { branches: [], otherwise: 'false' },
    tag: entry?.tag ?? { branches: [], otherwise: 'false' },
  }
  return (
    <SpamEditorForm
      values={values}
      fields={dnsblFields}
      stickyActions
      draftState={draftState}
      create={!entry}
      onSave={(patch, current) => (entry ? update.mutateAsync(patch) : create.mutateAsync(current))}
      onSaved={onSaved}
    />
  )
}

const extensionFields = [
  {
    key: 'extension',
    label: 'spam.fileExtensions.extension',
    control: 'text',
    maxLength: 128,
    immutable: true,
  },
  { key: 'content_types', label: 'spam.fileExtensions.contentTypes', control: 'strings' },
  { key: 'is_bad', label: 'spam.fileExtensions.bad', control: 'boolean' },
  { key: 'is_archive', label: 'spam.fileExtensions.archive', control: 'boolean' },
  { key: 'is_nz', label: 'spam.fileExtensions.nz', control: 'boolean' },
] as const satisfies readonly SpamField<api.FileExtensionCreate>[]

export function SpamFileExtensionForm({
  entry,
  onSaved,
  draftState,
}: {
  entry?: api.FileExtension
  onSaved?: () => void
  draftState?: SpamDraftState
}) {
  const create = useSpamMutation(api.createSpamFileExtension)
  const update = useSpamMutation((patch: api.FileExtensionPatch) =>
    api.patchSpamFileExtension(entry!.id, patch),
  )
  const values: api.FileExtensionCreate = entry ?? {
    extension: '',
    content_types: [],
    is_bad: false,
    is_archive: false,
    is_nz: false,
  }
  return (
    <SpamEditorForm
      values={values}
      fields={extensionFields}
      stickyActions
      draftState={draftState}
      create={!entry}
      onSave={(patch, current) => (entry ? update.mutateAsync(patch) : create.mutateAsync(current))}
      onSaved={onSaved}
    />
  )
}
