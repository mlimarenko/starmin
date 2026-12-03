import { describe, expect, it, vi } from 'vitest'
import { readFileSync } from 'node:fs'
import { adminCredentialStep, adminText } from './admin-context'

describe('administrator credential diagnostics', () => {
  it('requires a real entry in both catalogues for every acceptance label', () => {
    const source = readFileSync(new URL('./admin.spec.ts', import.meta.url), 'utf8')
    const keys = [
      ...source.matchAll(/(?:translate|button)\(\s*(?:page,\s*)?language,\s*'([^']+)'/g),
    ].map((match) => match[1])
    expect(keys.length).toBeGreaterThan(20)
    for (const language of ['en', 'ru'] as const) {
      for (const key of [...keys, 'auth.signIn']) {
        expect(
          adminText(language, key, {
            label: 'fixture@example.org',
            page: 1,
            count: 1,
            zone: 'GMT+03:00',
          }),
        ).not.toBe(key)
      }
      expect(() => adminText(language, 'missing.acceptance.label')).toThrow(
        'Missing acceptance label',
      )
      expect(() => adminText(language, 'pagination.pageNumber')).toThrow(
        'Missing acceptance label parameter',
      )
    }
  })

  it('closes a failed credential page and replaces the error without a cause', async () => {
    const close = vi.fn().mockResolvedValue(undefined)
    const original = new Error('credential-bearing browser diagnostic')
    let failure: unknown
    try {
      await adminCredentialStep({ close }, async () => {
        throw original
      })
    } catch (error) {
      failure = error
    }
    expect(close).toHaveBeenCalledOnce()
    expect(failure).toBeInstanceOf(Error)
    expect((failure as Error).message).toBe(
      'Native administrator credential operation failed; diagnostics withheld',
    )
    expect((failure as Error).cause).toBeUndefined()
    expect(failure).not.toBe(original)
  })

  it('also withholds a close failure and never closes a successful sign-in', async () => {
    const close = vi.fn().mockRejectedValue(new Error('private page diagnostic'))
    await expect(
      adminCredentialStep({ close }, async () => {
        throw new Error('private input')
      }),
    ).rejects.toThrow('diagnostics withheld')
    close.mockClear()
    await adminCredentialStep({ close }, async () => undefined)
    expect(close).not.toHaveBeenCalled()
  })
})
