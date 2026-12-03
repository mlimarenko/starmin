// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { downloadFile } from './file-download'

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('downloadFile', () => {
  it('downloads the supplied bytes with a safe filename and releases the object URL', () => {
    const blob = new Blob(['BEGIN:VCARD\r\nEND:VCARD\r\n'], { type: 'text/vcard' })
    const createObjectURL = vi.fn().mockReturnValue('blob:example')
    const revokeObjectURL = vi.fn()
    vi.stubGlobal('URL', { createObjectURL, revokeObjectURL })
    const click = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      expect(this.download).toBe('contact.vcf')
      expect(this.getAttribute('href')).toBe('blob:example')
      expect(this.isConnected).toBe(true)
    })
    downloadFile(blob, 'contact.vcf')
    expect(createObjectURL).toHaveBeenCalledExactlyOnceWith(blob)
    expect(click).toHaveBeenCalledTimes(1)
    expect(revokeObjectURL).toHaveBeenCalledExactlyOnceWith('blob:example')
    expect(document.querySelector('a')).toBeNull()
  })

  it('releases bytes and removes the anchor even when download initiation throws', () => {
    const revokeObjectURL = vi.fn()
    vi.stubGlobal('URL', {
      createObjectURL: vi.fn().mockReturnValue('blob:example'),
      revokeObjectURL,
    })
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {
      throw new Error('blocked')
    })
    expect(() => downloadFile(new Blob(), 'contact.vcf')).toThrow('blocked')
    expect(revokeObjectURL).toHaveBeenCalledExactlyOnceWith('blob:example')
    expect(document.querySelector('a')).toBeNull()
  })
})
