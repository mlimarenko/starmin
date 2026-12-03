// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'

import { I18nProvider } from '@/i18n/provider'
import { bytesToQuota, formatBytes, quotaPercent, quotaToBytes } from '@/lib/format'
import { QuotaBar } from './quota-bar'

beforeEach(() => vi.stubGlobal('localStorage', { getItem: () => 'en', setItem: () => {} }))
afterEach(() => vi.unstubAllGlobals())

function render(used: number, quota?: number | null) {
  return renderToStaticMarkup(
    <I18nProvider>
      <QuotaBar used={used} quota={quota} />
    </I18nProvider>,
  )
}

describe('quota values', () => {
  it('keeps the real percentage when the quota is exceeded', () => {
    expect(quotaPercent(125, 100)).toBe(125)
  })

  it('uses binary unit names for binary byte conversion', () => {
    expect(formatBytes(1024)).toBe('1.0 KiB')
    expect(formatBytes(1024 ** 2)).toBe('1.0 MiB')
    expect(formatBytes(1024 ** 3)).toBe('1.00 GiB')
  })

  it('does not report unknown usage as zero', () => {
    expect(quotaPercent(undefined, 100)).toBeNull()
    expect(quotaPercent(Number.NaN, 100)).toBeNull()
    expect(quotaPercent(-1, 100)).toBeNull()
    expect(quotaPercent(100, Number.POSITIVE_INFINITY)).toBeNull()
  })

  it('keeps byte amounts unchanged when units are renamed', () => {
    expect(quotaToBytes('1', 'GiB')).toBe(1024 ** 3)
    expect(bytesToQuota(1024 ** 3, 'MiB')).toBe('1024')
    expect(formatBytes(1024 ** 4)).toBe('1.00 TiB')
  })
})

describe('QuotaBar', () => {
  it('uses one concise summary row and one bar, with status only in accessible text', () => {
    const container = document.createElement('div')
    container.innerHTML = render(757.8 * 1024 ** 2, 1024 ** 3)
    const bar = container.querySelector('[role="progressbar"]')!
    const summary = bar.previousElementSibling!
    expect(bar.parentElement!.children).toHaveLength(2)
    expect(summary.textContent).toContain('757.8 MiB / 1.00 GiB')
    expect(summary.textContent).toContain('74%')
    expect(summary.children).toHaveLength(2)
    expect(bar.parentElement!.textContent).not.toContain('Filling up')
    expect(bar.getAttribute('aria-valuetext')).toContain('74%')
  })

  it.each([
    [0, 'bg-quota-low'],
    [59.9, 'bg-quota-low'],
    [60, 'bg-quota-medium'],
    [79.9, 'bg-quota-medium'],
    [80, 'bg-quota-high'],
    [94.9, 'bg-quota-high'],
    [95, 'bg-destructive'],
    [100, 'bg-destructive'],
  ] as const)('uses the appropriate color at %s percent', (used, color) => {
    expect(render(used, 100)).toContain(color)
  })

  it('does not let rounding decide the severity at the threshold', () => {
    expect(render(59.999, 100)).toContain('bg-quota-low')
    expect(render(94.999, 100)).toContain('bg-quota-high')
  })

  it('labels exactly full separately from an exceeded quota', () => {
    expect(render(100, 100)).toContain('Quota reached')
    expect(render(100, 100)).not.toContain('Quota exceeded')
  })

  it('exposes the actual determinate progress value to assistive technology', () => {
    expect(render(25, 100)).toContain('aria-valuenow="25"')
  })

  it('labels unlimited without a percentage or progress bar', () => {
    for (const quota of [0, null, undefined]) {
      const html = render(1024, quota)
      expect(html).toContain('Unlimited')
      expect(html).not.toContain('role="progressbar"')
    }
  })

  it('shows over-quota percentage while clamping only the visual bar', () => {
    const html = render(125, 100)
    expect(html).toContain('125%')
    expect(html).toContain('Quota exceeded')
    expect(html).toContain('aria-valuenow="100"')
    expect(html).toContain('translateX(-0%)')
  })
})
