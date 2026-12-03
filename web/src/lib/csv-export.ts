import { downloadFile } from './file-download'

export interface CsvColumn<T> {
  id: string
  header: string
  accessor?: (item: T) => unknown
}

/**
 * Sanitize a cell string against CSV formula injection (CSV injection).
 * If the string begins with =, +, -, @, \t, or \r, prepend a single quote '.
 * This prevents spreadsheet applications (Excel, LibreOffice, Google Sheets)
 * from evaluating untrusted cell contents as formulas.
 */
export function sanitizeCsvFormula(value: string): string {
  if (/^[\s\uFEFF]*[=+\-@]|^[\t\r\n]/u.test(value)) {
    return `'${value}`
  }
  return value
}

/**
 * Convert any primitive or array value into its faithful string representation for CSV export.
 * Numbers, booleans, and arrays are preserved faithfully.
 * Null and undefined produce empty strings.
 * Callers explicitly select public columns; this function never inspects other fields.
 */
export function formatCsvValue(raw: unknown): string {
  if (raw === null || raw === undefined) {
    return ''
  }
  if (typeof raw === 'boolean') {
    return raw ? 'true' : 'false'
  }
  if (typeof raw === 'number') {
    return Number.isFinite(raw) ? String(raw) : ''
  }
  if (Array.isArray(raw)) {
    return raw.map((item) => (item === null || item === undefined ? '' : String(item))).join('; ')
  }
  return String(raw)
}

/**
 * Format a single CSV cell according to RFC 4180 rules.
 * Applies formula sanitization before escaping quotes and wrapping in quotes
 * if the value contains commas, double quotes, or newlines.
 */
export function escapeCsvCell(raw: unknown): string {
  const formatted = formatCsvValue(raw)
  const str = typeof raw === 'number' ? formatted : sanitizeCsvFormula(formatted)
  if (str.includes('"') || str.includes(',') || str.includes('\n') || str.includes('\r')) {
    return `"${str.replaceAll('"', '""')}"`
  }
  return str
}

/**
 * Generate a complete RFC 4180 CSV string with UTF-8 BOM.
 * UTF-8 BOM (\uFEFF) ensures proper decoding in Microsoft Excel and other desktop tools.
 */
export function generateCsv<T>(data: readonly T[], columns: readonly CsvColumn<T>[]): string {
  const headerLine = columns.map((col) => escapeCsvCell(col.header)).join(',')
  const rows = data.map((item) =>
    columns
      .map((col) => {
        const val = col.accessor ? col.accessor(item) : (item as Record<string, unknown>)[col.id]
        return escapeCsvCell(val)
      })
      .join(','),
  )

  return '\uFEFF' + [headerLine, ...rows].join('\r\n')
}

/**
 * Trigger browser file download with a generic, safe filename (no hostnames or deployment info).
 */
export function downloadCsv(csvContent: string, baseFilename: string): void {
  const blob = new Blob([csvContent], { type: 'text/csv;charset=utf-8;' })
  downloadFile(blob, `${baseFilename}.csv`)
}
