import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'

import { Skeleton } from './skeleton'

describe('Skeleton', () => {
  it('uses a neutral background without flashing or branded accent colours', () => {
    const markup = renderToStaticMarkup(<Skeleton />)
    expect(markup).toContain('bg-muted')
    expect(markup).not.toContain('bg-accent')
    expect(markup).not.toContain('animate-')
    expect(markup).toContain('data-slot="skeleton"')
  })

  it('preserves caller sizing and accessibility attributes', () => {
    const markup = renderToStaticMarkup(<Skeleton className="h-8 w-full" aria-hidden="true" />)
    expect(markup).toContain('h-8 w-full')
    expect(markup).toContain('aria-hidden="true"')
  })
})
