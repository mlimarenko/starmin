import { describe, expect, it } from 'vitest'

import type { SpamClassifierModel } from '@/api/endpoints'
import { classifierModel, classifierModelFields } from './spam-classifier'

const model: SpamClassifierModel = {
  kind: 'FtrlCcfh',
  parameters: { alpha: 2, beta: 1, l1_ratio: 0.001, l2_ratio: 0.0001, num_features: '20' },
  indicator_parameters: { alpha: 3, beta: 2, l1_ratio: 0.01, l2_ratio: 0.001, num_features: '18' },
  feature_l2_normalize: true,
  feature_log_scale: false,
}

describe('classifier model editor', () => {
  it('round trips every typed model without swapping indicator parameters', () => {
    const fields = classifierModelFields(model, model)!
    expect(classifierModel(fields)).toEqual(model)
    expect(classifierModel({ ...fields, kind: 'Disabled' })).toEqual({ kind: 'Disabled' })
    expect(classifierModel({ ...fields, kind: 'FtrlFh' })).toEqual({
      kind: 'FtrlFh',
      parameters: model.parameters,
      feature_l2_normalize: true,
      feature_log_scale: false,
    })
    expect(classifierModelFields({ kind: 'Disabled' }, { kind: 'Disabled' })).toBeNull()
  })
  it('uses the supplied starting values only when enabling a disabled model', () => {
    const fields = classifierModelFields({ kind: 'Disabled' }, model)!
    expect(fields.kind).toBe('Disabled')
    expect(classifierModel({ ...fields, kind: 'FtrlCcfh' })).toEqual(model)
  })
})
