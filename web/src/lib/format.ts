const KIB = 1024
const MIB = KIB * 1024
const GIB = MIB * 1024
const TIB = GIB * 1024

export type QuotaUnit = 'MiB' | 'GiB'

/** Binary size, using IEC units so the label matches the byte conversion. */
export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) return '—'
  if (bytes < KIB) return `${bytes} B`
  if (bytes < MIB) return `${(bytes / KIB).toFixed(1)} KiB`
  if (bytes < GIB) return `${(bytes / MIB).toFixed(1)} MiB`
  if (bytes < TIB) return `${(bytes / GIB).toFixed(2)} GiB`
  return `${(bytes / TIB).toFixed(2)} TiB`
}

/** Convert a binary-unit quota to bytes. Empty or non-positive means unlimited (0). */
export function quotaToBytes(value: string, unit: QuotaUnit): number {
  const amount = Number.parseFloat(value.replace(',', '.'))
  if (!Number.isFinite(amount) || amount <= 0) return 0
  const factor = unit === 'GiB' ? GIB : MIB
  return Math.round(amount * factor)
}

/** Value in the chosen unit for an existing byte quota. */
export function bytesToQuota(bytes: number | null | undefined, unit: QuotaUnit): string {
  if (!bytes) return ''
  const factor = unit === 'GiB' ? GIB : MIB
  const value = bytes / factor
  return Number.isInteger(value) ? String(value) : value.toFixed(2)
}

export function formatDateTime(value: string | null | undefined): string {
  if (!value) return '—'
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return value
  return date.toLocaleString()
}

export function formatDate(value: string | null | undefined): string {
  if (!value) return '—'
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return value
  return date.toLocaleDateString()
}

/** Display a server-provided fixed offset without using the browser's time zone. */
export function formatUtcOffset(offset: string): string {
  return `GMT${offset.slice(0, 3)}:${offset.slice(3)}`
}

/** Actual percentage (including over-quota), or `null` for unlimited/unknown. */
export function quotaPercent(
  used: number | null | undefined,
  quota: number | null | undefined,
): number | null {
  if (used === null || used === undefined || quota === null || quota === undefined) return null
  if (!Number.isFinite(used) || !Number.isFinite(quota) || used < 0 || quota <= 0) return null
  const percent = (used / quota) * 100
  return Number.isFinite(percent) ? percent : null
}

function formatAddress(address: { name?: string | null; email: string }): string {
  return address.name ? `${address.name} <${address.email}>` : address.email
}

export function formatAddressList(addresses: { name?: string | null; email: string }[]): string {
  return addresses.map(formatAddress).join(', ')
}

/** Split form entries separated by whitespace, commas or semicolons. */
export function splitEntries(text: string): string[] {
  return text
    .split(/[\s,;]+/)
    .map((part) => part.trim())
    .filter((part) => part.length > 0)
}

const PASSWORD_ALPHABET = 'abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789!@#$%^&*-_=+'

/** Random password from a fixed alphabet; uses the platform CSPRNG. */
export function generatePassword(length = 20): string {
  const values = new Uint32Array(length)
  crypto.getRandomValues(values)
  let password = ''
  for (const value of values) {
    password += PASSWORD_ALPHABET[value % PASSWORD_ALPHABET.length]
  }
  return password
}

export async function copyToClipboard(text: string): Promise<boolean> {
  if (typeof navigator === 'undefined' || !navigator.clipboard) return false
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    return false
  }
}
