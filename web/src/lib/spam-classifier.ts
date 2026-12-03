import type { FtrlParameters, SpamClassifierModel } from '@/api/endpoints'

/** Form fields are flat, but a model write is one explicit native model replacement. */
export type ClassifierModelFields = FtrlParameters & {
  kind: SpamClassifierModel['kind']
  feature_l2_normalize: boolean
  feature_log_scale: boolean
  indicator_alpha: number
  indicator_beta: number
  indicator_l1_ratio: number
  indicator_l2_ratio: number
  indicator_num_features: FtrlParameters['num_features']
}

export function classifierModelFields(
  model: SpamClassifierModel,
  defaults: SpamClassifierModel,
): ClassifierModelFields | null {
  const base = model.kind === 'Disabled' ? defaults : model
  if (base.kind === 'Disabled') return null
  // A newly selected model starts with the displayed parameter values, not hidden native defaults.
  const indicators = base.kind === 'FtrlCcfh' ? base.indicator_parameters : base.parameters
  return {
    kind: model.kind,
    ...base.parameters,
    feature_l2_normalize: base.feature_l2_normalize,
    feature_log_scale: base.feature_log_scale,
    indicator_alpha: indicators.alpha,
    indicator_beta: indicators.beta,
    indicator_l1_ratio: indicators.l1_ratio,
    indicator_l2_ratio: indicators.l2_ratio,
    indicator_num_features: indicators.num_features,
  }
}

export function classifierModel(values: ClassifierModelFields): SpamClassifierModel {
  if (values.kind === 'Disabled') return { kind: 'Disabled' }
  const parameters: FtrlParameters = {
    alpha: values.alpha,
    beta: values.beta,
    l1_ratio: values.l1_ratio,
    l2_ratio: values.l2_ratio,
    num_features: values.num_features,
  }
  const common = {
    parameters,
    feature_l2_normalize: values.feature_l2_normalize,
    feature_log_scale: values.feature_log_scale,
  }
  return values.kind === 'FtrlFh'
    ? { kind: 'FtrlFh', ...common }
    : {
        kind: 'FtrlCcfh',
        ...common,
        indicator_parameters: {
          alpha: values.indicator_alpha,
          beta: values.indicator_beta,
          l1_ratio: values.indicator_l1_ratio,
          l2_ratio: values.indicator_l2_ratio,
          num_features: values.indicator_num_features,
        },
      }
}
