import { describe, expect, it, vi } from 'vitest'
import { createNativeDomain, updateNativeDomain } from './endpoints'

const sdk = vi.hoisted(() => ({ nativeDomainCreate: vi.fn(), nativeDomainUpdate: vi.fn() }))
vi.mock('./generated/sdk.gen', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./generated/sdk.gen')>()),
  ...sdk,
}))

describe('native domain write readback', () => {
  const domain = { id: 'b', name: 'example.com', enabled: false, dkim: { mode: 'manual' } }
  const response = (status: number) => new Response(null, { status })

  it('does not trust success headers if the body could not be read', async () => {
    sdk.nativeDomainCreate.mockResolvedValueOnce({
      response: response(201),
      error: new Error('connection lost'),
    })
    await expect(createNativeDomain({ name: domain.name })).rejects.toMatchObject({
      status: 201,
      code: 'domains.save_unknown',
    })
  })

  it('requires a valid readback and the selected identity', async () => {
    sdk.nativeDomainUpdate
      .mockResolvedValueOnce({ response: response(200), data: { ...domain, id: 'c' } })
      .mockResolvedValueOnce({ response: response(200), data: { ...domain, dkim: null } })
      .mockResolvedValueOnce({ response: response(200), data: domain })
    const write = () => updateNativeDomain(domain.id, { name: domain.name, description: '' })
    await expect(write()).rejects.toMatchObject({ code: 'domains.save_unknown' })
    await expect(write()).rejects.toMatchObject({ code: 'domains.save_unknown' })
    await expect(write()).resolves.toEqual(domain)
  })

  it('only accepts a string RSA size for an automatic DKIM policy', async () => {
    const automatic = { ...domain, dkim: { mode: 'automatic', rsa_key_size: 'rsa2048' } }
    sdk.nativeDomainCreate
      .mockResolvedValueOnce({
        response: response(201),
        data: { ...automatic, dkim: { ...automatic.dkim, rsa_key_size: ['rsa2048'] } },
      })
      .mockResolvedValueOnce({ response: response(201), data: automatic })
    const write = () => createNativeDomain({ name: domain.name })
    await expect(write()).rejects.toMatchObject({ code: 'domains.save_unknown' })
    await expect(write()).resolves.toEqual(automatic)
  })
})
