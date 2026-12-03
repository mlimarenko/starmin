import { quotaToBytes, type QuotaUnit } from './format'

/** Never treat a mistyped bulk quota as an instruction to remove all limits. */
export function parseBulkQuota(value: string, unit: QuotaUnit): number | null {
  const normalized = value.trim().replace(',', '.')
  if (normalized === '') return null
  if (!/^\d+(?:\.\d+)?$/.test(normalized)) return null
  if (Number(normalized) === 0) return 0
  const bytes = quotaToBytes(normalized, unit)
  // Prevent an accidental near-zero limit on every selected mailbox.
  return Number.isSafeInteger(bytes) && bytes >= 1024 * 1024 ? bytes : null
}
