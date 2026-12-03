// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'

import { FieldHelp } from './field-help'
import { TooltipProvider } from '@/components/ui/tooltip'

afterEach(() => {
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

it('keeps details out of the page until requested and supports click and Escape', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn()
      unobserve = vi.fn()
      disconnect = vi.fn()
    },
  )
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  try {
    await act(async () => {
      root.render(
        <TooltipProvider>
          <FieldHelp label="Mask syntax">Up to 100 masks, 320 bytes each.</FieldHelp>
        </TooltipProvider>,
      )
    })
    const trigger = container.querySelector<HTMLButtonElement>('button')!
    expect(trigger.type).toBe('button')
    expect(trigger.getAttribute('aria-label')).toBe('Mask syntax')
    expect(document.querySelector('[role="tooltip"]')).toBeNull()
    await act(async () => trigger.click())
    expect(document.querySelector('[role="tooltip"]')?.textContent).toContain('320 bytes')
    expect(trigger.getAttribute('aria-describedby')).toBeTruthy()
    await act(async () => {
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    })
    expect(document.querySelector('[role="tooltip"]')).toBeNull()
  } finally {
    await act(async () => root.unmount())
  }
})
