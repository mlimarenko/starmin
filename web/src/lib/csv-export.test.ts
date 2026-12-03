import { describe, expect, it } from 'vitest'
import { escapeCsvCell, formatCsvValue, generateCsv, sanitizeCsvFormula } from './csv-export'

describe('sanitizeCsvFormula', () => {
  it('escapes leading formula characters (=, +, -, @, \\t, \\r)', () => {
    expect(sanitizeCsvFormula('=1+1')).toBe("'=1+1")
    expect(sanitizeCsvFormula('+cmd')).toBe("'+cmd")
    expect(sanitizeCsvFormula('-calc')).toBe("'-calc")
    expect(sanitizeCsvFormula('@SUM(A1)')).toBe("'@SUM(A1)")
    expect(sanitizeCsvFormula('\tcmd')).toBe("'\tcmd")
    expect(sanitizeCsvFormula('\rcmd')).toBe("'\rcmd")
  })

  it('leaves safe characters unescaped', () => {
    expect(sanitizeCsvFormula('hello world')).toBe('hello world')
    expect(sanitizeCsvFormula('12345')).toBe('12345')
    expect(sanitizeCsvFormula('alice@example.com')).toBe('alice@example.com')
  })

  it('escapes formula prefixes hidden behind whitespace and leading control characters', () => {
    for (const value of [' =1+1', '\uFEFF@SUM(A1)', '\n+cmd', '\t=1+1', '\r-1']) {
      expect(sanitizeCsvFormula(value)).toBe(`'${value}`)
    }
  })
})

describe('formatCsvValue', () => {
  it('handles null and undefined as empty strings', () => {
    expect(formatCsvValue(null)).toBe('')
    expect(formatCsvValue(undefined)).toBe('')
  })

  it('formats booleans faithfully', () => {
    expect(formatCsvValue(true)).toBe('true')
    expect(formatCsvValue(false)).toBe('false')
  })

  it('formats numbers faithfully', () => {
    expect(formatCsvValue(42)).toBe('42')
    expect(formatCsvValue(0)).toBe('0')
    expect(formatCsvValue(-15.5)).toBe('-15.5')
  })

  it('formats arrays with semicolon separator', () => {
    expect(formatCsvValue(['one', 'two', 'three'])).toBe('one; two; three')
    expect(formatCsvValue([])).toBe('')
  })
})

describe('escapeCsvCell', () => {
  it('keeps numeric negative values numeric but escapes negative-looking untrusted strings', () => {
    expect(escapeCsvCell(-15.5)).toBe('-15.5')
    expect(escapeCsvCell('-15.5')).toBe("'-15.5")
  })
  it('wraps and escapes quotes when commas, quotes, or newlines are present', () => {
    expect(escapeCsvCell('Hello, world')).toBe('"Hello, world"')
    expect(escapeCsvCell('Say "Hello"')).toBe('"Say ""Hello"""')
    expect(escapeCsvCell('Line1\nLine2')).toBe('"Line1\nLine2"')
  })

  it('protects against combined formula injection and quotes', () => {
    expect(escapeCsvCell('=cmd|" /C calc"!A0')).toBe('"\'=cmd|"" /C calc""!A0"')
  })
})

describe('generateCsv', () => {
  interface TestItem {
    id: string
    name: string
    count: number
    active: boolean
    tags: string[]
    description?: string | null
  }

  const items: TestItem[] = [
    {
      id: '1',
      name: 'Alice',
      count: 10,
      active: true,
      tags: ['admin', 'sales'],
      description: 'First, person',
    },
    {
      id: '2',
      name: '=DDE("cmd";"calc")',
      count: 0,
      active: false,
      tags: [],
      description: null,
    },
    {
      id: '3',
      name: 'Bob "The Builder"',
      count: -5,
      active: true,
      tags: ['ops'],
      description: 'Multi\nline',
    },
  ]

  const columns = [
    { id: 'id', header: 'ID' },
    { id: 'name', header: 'Full Name' },
    { id: 'count', header: 'Count' },
    { id: 'active', header: 'Active' },
    { id: 'tags', header: 'Tags' },
    { id: 'description', header: 'Description' },
  ]

  it('generates standard RFC 4180 CSV with UTF-8 BOM', () => {
    const csv = generateCsv(items, columns)
    expect(csv.startsWith('\uFEFF')).toBe(true)

    const lines = csv.slice(1).split('\r\n')
    expect(lines[0]).toBe('ID,Full Name,Count,Active,Tags,Description')

    // Row 1
    expect(lines[1]).toBe('1,Alice,10,true,admin; sales,"First, person"')

    // Row 2 (formula injection defense on =DDE)
    expect(lines[2]).toBe('2,"\'=DDE(""cmd"";""calc"")",0,false,,')

    // Row 3
    expect(lines[3]).toContain('Bob ""The Builder""')
    expect(lines[3]).toContain(',-5,true,')
  })
})
