import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { Button } from './button'
import { Switch } from './switch'
import { Tabs, TabsList, TabsTrigger } from './tabs'

describe('interactive geometry remains responsive without layout transitions', () => {
  for (const [name, element] of [
    ['button', <Button className="w-full">Download</Button>],
    ['switch', <Switch />],
    [
      'tabs',
      <Tabs defaultValue="one">
        <TabsList>
          <TabsTrigger value="one">One</TabsTrigger>
        </TabsList>
      </Tabs>,
    ],
  ] as const) {
    it(`${name} limits transitions to colors instead of animating width and height`, () => {
      const html = renderToStaticMarkup(element)
      expect(html).toContain('transition-colors')
      expect(html).not.toContain('transition-all')
    })
  }
})
