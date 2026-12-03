import { describe, expect, it } from 'vitest'
import { colourForeground, faviconUrl, themeStyle } from './branding'

describe('branding tokens', () => {
  it('picks readable text on extreme and default brand colours', () => {
    expect(colourForeground('#000000')).toBe('#ffffff')
    expect(colourForeground('#ffffff')).toBe('#000000')
    expect(colourForeground('#4f46e5')).toBe('#ffffff')
    expect(colourForeground('#2dd4bf')).toBe('#000000')
  })
  it('uses the same brand colours and contrasting text for controls and navigation', () => {
    const style = themeStyle({ primary: '#4f46e5', accent: '#2dd4bf' }) as Record<string, string>
    expect(style['--primary']).toBe('#4f46e5')
    expect(style['--sidebar-primary']).toBe(style['--primary'])
    expect(style['--accent-foreground']).toBe('#000000')
    expect(style['--sidebar-accent-foreground']).toBe(style['--accent-foreground'])
    expect(style['--ring']).toBe(style['--primary'])
  })
  it('starts with the trusted built-in icon', () => expect(faviconUrl()).toBe('/favicon.svg'))
})
