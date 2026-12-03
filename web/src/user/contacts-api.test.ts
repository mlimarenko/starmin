import { describe, expect, it, vi } from 'vitest'
import { ApiError } from '@/api/client'
import { exportContact, importContacts } from './contacts-api'

const { contactExport, contactImport } = vi.hoisted(() => ({
  contactExport: vi.fn(),
  contactImport: vi.fn(),
}))
vi.mock('@/api/user-generated/sdk.gen', () => ({ contactExport, contactImport }))

describe('contact transfer SDK boundary', () => {
  it('reads the SDK-parsed native blob once with cancellation and an opaque contact ID', async () => {
    const blob = new Blob(['BEGIN:VCARD\r\nEND:VCARD\r\n'], { type: 'text/vcard' })
    const response = new Response('', { status: 200 })
    const responseBlob = vi.spyOn(response, 'blob')
    contactExport.mockResolvedValue({ data: blob, response })
    const controller = new AbortController()
    expect(await exportContact('opaque/id', controller.signal)).toBe(blob)
    expect(contactExport).toHaveBeenLastCalledWith({
      path: { id: 'opaque/id' },
      parseAs: 'blob',
      signal: controller.signal,
    })
    expect(responseBlob).not.toHaveBeenCalled()
  })

  it('rejects a failed export by its stable code, not as a downloadable error blob', async () => {
    contactExport.mockResolvedValue({
      error: { code: 'contact.export_changed', message: 'Changed' },
      response: new Response('', { status: 409 }),
    })
    await expect(exportContact('opaque', new AbortController().signal)).rejects.toMatchObject({
      code: 'contact.export_changed',
      status: 409,
    })
  })

  it('rejects a malformed successful non-blob response', async () => {
    contactExport.mockResolvedValue({
      data: 'not a parsed blob',
      response: new Response('', { status: 200 }),
    })
    await expect(exportContact('opaque', new AbortController().signal)).rejects.toBeInstanceOf(
      ApiError,
    )
  })

  it('submits the raw vCard and selected book through one generated mutation', async () => {
    const result = { created: [], failed: [] }
    contactImport.mockResolvedValue({ data: result, response: new Response('', { status: 200 }) })
    expect(await importContacts('BEGIN:VCARD\r\nEND:VCARD\r\n', 'chosen')).toBe(result)
    expect(contactImport).toHaveBeenLastCalledWith({
      body: { content: 'BEGIN:VCARD\r\nEND:VCARD\r\n', address_book_id: 'chosen' },
    })
  })
})
