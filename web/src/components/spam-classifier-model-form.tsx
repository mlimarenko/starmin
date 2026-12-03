import type { SpamClassifierModel } from '@/api/endpoints'
import { SpamEditorForm } from '@/components/spam-editor-form'
import { useI18n } from '@/i18n/provider'
import { classifierModel, classifierModelFields } from '@/lib/spam-classifier'
import type { ClassifierModelFields } from '@/lib/spam-classifier'
import type { SpamField } from '@/lib/spam-editor'

const enabled = { key: 'kind', equals: ['FtrlFh', 'FtrlCcfh'] } as const
const indicators = { key: 'kind', equals: 'FtrlCcfh' } as const
const sizes = Array.from({ length: 13 }, (_, index) => ({
  value: String(index + 16),
  label: `2^${index + 16}`,
}))
const fields = [
  {
    key: 'kind',
    label: 'spam.editor.model',
    control: 'select',
    options: [
      { value: 'Disabled', label: 'spam.editor.disabled' },
      { value: 'FtrlFh', label: 'spam.editor.modelFh' },
      { value: 'FtrlCcfh', label: 'spam.editor.modelCcfh' },
    ],
  },
  { key: 'alpha', label: 'spam.editor.alpha', control: 'number', min: 0, when: enabled },
  { key: 'beta', label: 'spam.editor.beta', control: 'number', min: 0, when: enabled },
  { key: 'l1_ratio', label: 'spam.editor.l1Ratio', control: 'number', min: 0, when: enabled },
  { key: 'l2_ratio', label: 'spam.editor.l2Ratio', control: 'number', min: 0, when: enabled },
  {
    key: 'num_features',
    label: 'spam.editor.numFeatures',
    control: 'select',
    options: sizes,
    when: enabled,
  },
  {
    key: 'feature_l2_normalize',
    label: 'spam.editor.featureL2Normalize',
    control: 'boolean',
    when: enabled,
  },
  {
    key: 'feature_log_scale',
    label: 'spam.editor.featureLogScale',
    control: 'boolean',
    when: enabled,
  },
  {
    key: 'indicator_alpha',
    label: 'spam.editor.indicatorAlpha',
    control: 'number',
    min: 0,
    when: indicators,
  },
  {
    key: 'indicator_beta',
    label: 'spam.editor.indicatorBeta',
    control: 'number',
    min: 0,
    when: indicators,
  },
  {
    key: 'indicator_l1_ratio',
    label: 'spam.editor.indicatorL1',
    control: 'number',
    min: 0,
    when: indicators,
  },
  {
    key: 'indicator_l2_ratio',
    label: 'spam.editor.indicatorL2',
    control: 'number',
    min: 0,
    when: indicators,
  },
  {
    key: 'indicator_num_features',
    label: 'spam.editor.indicatorSize',
    control: 'select',
    options: sizes,
    when: indicators,
  },
] as const satisfies readonly SpamField<ClassifierModelFields>[]

export function SpamClassifierModelForm({
  model,
  defaults,
  onSave,
}: {
  model: SpamClassifierModel
  defaults: SpamClassifierModel
  onSave: (model: SpamClassifierModel) => Promise<unknown>
}) {
  const { t } = useI18n()
  const values = classifierModelFields(model, defaults)
  if (!values) return null
  return (
    <section className="flex flex-col gap-4 border-t pt-4">
      <h3 className="text-sm font-semibold">{t('spam.editor.model')}</h3>
      <p className="text-sm text-muted-foreground">{t('spam.editor.modelHint')}</p>
      <SpamEditorForm
        values={values}
        fields={fields}
        columns={2}
        onSave={(_patch, current) => onSave(classifierModel(current))}
      />
    </section>
  )
}
