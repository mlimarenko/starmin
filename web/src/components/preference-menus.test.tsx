// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { I18nProvider } from '@/i18n/provider'
import { Button } from './ui/button'
import { LanguageMenu } from './preference-menus'
import dropdownSource from './ui/dropdown-menu.tsx?raw'
import selectSource from './ui/select.tsx?raw'

beforeEach(() => vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true))
afterEach(() => vi.unstubAllGlobals())

describe('branded interactive colour pairs', () => {
  it.each(['outline', 'ghost'] as const)(
    '%s keeps the full accent under its accent foreground',
    (variant) => {
      const markup = renderToStaticMarkup(<Button variant={variant}>Action</Button>)
      expect(markup).toContain('hover:bg-accent')
      expect(markup).toContain('hover:text-accent-foreground')
      expect(markup).not.toMatch(/dark:hover:bg-(?:input|accent)\//)
    },
  )

  it('language choices inherit the focussed menu foreground and preserve selection', async () => {
    const host = document.createElement('div')
    document.body.append(host)
    const root = createRoot(host)
    const select = vi.fn()
    try {
      await act(async () => {
        root.render(
          <I18nProvider>
            <LanguageMenu
              value="en"
              choices={[
                { code: 'en', label: 'English' },
                { code: 'ru', label: 'Russian' },
              ]}
              onSelect={select}
            />
          </I18nProvider>,
        )
      })
      await act(async () => {
        host
          .querySelector('button')!
          .dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))
      })
      const items = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')]
      expect(items).toHaveLength(2)
      for (const item of items) {
        expect(item.querySelector('span')!.className).not.toMatch(
          /text-(?:foreground|muted-foreground)/,
        )
      }
      expect(items[0].querySelector('span')!.className).toContain('font-medium')
      await act(async () => items[1].click())
      expect(select).toHaveBeenCalledExactlyOnceWith('ru')
    } finally {
      await act(async () => root.unmount())
      host.remove()
    }
  })

  it.each(['dropdown-menu', 'select'])(
    '%s does not override highlighted foreground on default icons',
    (name) => {
      const source = name === 'select' ? selectSource : dropdownSource
      // The closed SelectTrigger keeps its neutral dark fill with the normal foreground,
      // not accent-foreground. All default icons still inherit their owning control's colour.
      const interactive = source
      expect(interactive).not.toContain("[&_svg:not([class*='text-'])]:text-muted-foreground")
      if (name === 'dropdown-menu')
        expect(interactive).not.toContain('tracking-widest text-muted-foreground')
    },
  )
})
