import * as api from '@/api/endpoints'
import { useSpamMutation } from '@/api/queries'
import { SpamEditorForm } from '@/components/spam-editor-form'
import { SpamClassifierModelForm } from '@/components/spam-classifier-model-form'
import { useI18n } from '@/i18n/provider'
import type { SpamField } from '@/lib/spam-editor'

type DnsblSettings = NonNullable<api.DnsblView['settings']>
type ClassifierSettings = NonNullable<api.ClassifierView['settings']>
type PyzorSettings = NonNullable<api.PyzorView['settings']>

const dnsblFields = [
  { key: 'ip', label: 'spam.dnsbl.ipLimit', control: 'number', min: 1, integer: true },
  { key: 'domain', label: 'spam.dnsbl.domainLimit', control: 'number', min: 1, integer: true },
  { key: 'email', label: 'spam.dnsbl.emailLimit', control: 'number', min: 1, integer: true },
  { key: 'url', label: 'spam.dnsbl.urlLimit', control: 'number', min: 1, integer: true },
] as const satisfies readonly SpamField<DnsblSettings>[]

const classifierFields = [
  {
    key: 'hold_samples_for_ms',
    label: 'spam.classifier.holdSamples',
    control: 'number',
    min: 0,
    integer: true,
    scale: 86_400_000,
  },
  {
    key: 'train_frequency_ms',
    label: 'spam.classifier.trainFrequency',
    control: 'number',
    min: 0,
    integer: true,
    nullable: true,
    scale: 3_600_000,
    hint: 'spam.editor.trainFrequencyHint',
  },
  {
    key: 'reservoir_capacity',
    label: 'spam.classifier.reservoir',
    control: 'number',
    min: 100,
    max: 100_000,
    integer: true,
  },
  {
    key: 'min_ham_samples',
    label: 'spam.classifier.minHam',
    control: 'number',
    min: 1,
    max: 10_000,
    integer: true,
  },
  {
    key: 'min_spam_samples',
    label: 'spam.classifier.minSpam',
    control: 'number',
    min: 1,
    max: 10_000,
    integer: true,
  },
  {
    key: 'learn_spam_from_rbl_hits',
    label: 'spam.classifier.learnSpamRbl',
    control: 'number',
    min: 0,
    max: 100,
    integer: true,
  },
  { key: 'learn_ham_from_card', label: 'spam.classifier.learnHamCard', control: 'boolean' },
  { key: 'learn_ham_from_reply', label: 'spam.classifier.learnHamReply', control: 'boolean' },
  { key: 'learn_spam_from_traps', label: 'spam.classifier.learnSpamTraps', control: 'boolean' },
] as const satisfies readonly SpamField<ClassifierSettings>[]

const pyzorFields = [
  { key: 'enable', label: 'spam.pyzor.enable', control: 'boolean' },
  { key: 'host', label: 'spam.pyzor.host', control: 'text', maxLength: 253 },
  { key: 'port', label: 'spam.pyzor.port', control: 'number', min: 100, max: 65535, integer: true },
  { key: 'timeout_ms', label: 'spam.pyzor.timeout', control: 'number', min: 0, integer: true },
  { key: 'ratio', label: 'spam.pyzor.ratio', control: 'number', min: 0, max: 1 },
  {
    key: 'allow_count',
    label: 'spam.pyzor.allowCount',
    control: 'number',
    min: 1,
    max: 1000,
    integer: true,
  },
  {
    key: 'block_count',
    label: 'spam.pyzor.blockCount',
    control: 'number',
    min: 1,
    max: 1000,
    integer: true,
  },
] as const satisfies readonly SpamField<PyzorSettings>[]

function NativeDefaultsNote({ configured }: { configured: boolean }) {
  const { t } = useI18n()
  return configured ? null : (
    <p role="note" className="text-sm text-muted-foreground">
      {t('spam.editor.nativeDefaults')}
    </p>
  )
}

export function SpamDnsblSettingsForm({ view }: { view: api.DnsblView }) {
  const save = useSpamMutation(api.patchSpamDnsblSettings)
  return (
    <div className="flex flex-col gap-4">
      <NativeDefaultsNote configured={view.configured} />
      <SpamEditorForm
        values={view.settings ?? view.native_defaults}
        fields={dnsblFields}
        columns={2}
        onSave={(patch) => save.mutateAsync(patch)}
      />
    </div>
  )
}

export function SpamClassifierForm({ view }: { view: api.ClassifierView }) {
  const save = useSpamMutation(api.patchSpamClassifier)
  const settings = view.settings ?? view.native_defaults
  return (
    <div className="flex flex-col gap-4">
      <NativeDefaultsNote configured={view.configured} />
      <SpamEditorForm
        values={settings}
        fields={classifierFields}
        columns={2}
        onSave={(patch) => save.mutateAsync(patch)}
      />
      <SpamClassifierModelForm
        model={settings.model}
        defaults={view.native_defaults.model}
        onSave={(model) => save.mutateAsync({ model })}
      />
    </div>
  )
}

export function SpamPyzorForm({ view }: { view: api.PyzorView }) {
  const save = useSpamMutation(api.patchSpamPyzor)
  return (
    <div className="flex flex-col gap-4">
      <NativeDefaultsNote configured={view.configured} />
      <SpamEditorForm
        values={view.settings ?? view.native_defaults}
        fields={pyzorFields}
        columns={2}
        onSave={(patch) => save.mutateAsync(patch)}
      />
    </div>
  )
}
