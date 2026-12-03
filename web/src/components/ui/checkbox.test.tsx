import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { Checkbox } from './checkbox'

describe('checkbox selected state', () => {
  it('keeps the primary background in dark mode instead of the unselected input background', () => {
    const html = renderToStaticMarkup(<Checkbox checked />)
    expect(html).toContain('aria-checked="true"')
    expect(html).toContain('dark:data-[state=checked]:bg-primary')
    expect(html).toContain('lucide-check')
  })
  it('gives an indeterminate selection the same contrast and a minus indicator', () => {
    const html = renderToStaticMarkup(<Checkbox checked="indeterminate" />)
    expect(html).toContain('aria-checked="mixed"')
    expect(html).toContain('dark:data-[state=indeterminate]:bg-primary')
    expect(html).toContain('lucide-minus')
    expect(html).not.toContain('lucide-check')
  })
})
