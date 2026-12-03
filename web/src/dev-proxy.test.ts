import { createServer as createHttpServer } from 'node:http'
import { createServer as createViteServer } from 'vite'
import { describe, expect, it } from 'vitest'
import createConfig from '../vite.config'

describe('development origin boundary', () => {
  it.each([
    ['admin', 5173],
    ['user', 5174],
  ] as const)('keeps the %s browser Host and Origin on its documented fixed port', (mode, port) => {
    const config = createConfig({ command: 'serve', mode })
    expect(config.server?.host).toBe('localhost')
    expect(config.server?.port).toBe(port)
    expect(config.server?.strictPort).toBe(true)
    const proxy = config.server?.proxy?.['/api/v1']
    expect(typeof proxy).toBe('object')
    if (!proxy || typeof proxy === 'string') throw new Error('missing API proxy')
    expect(proxy.changeOrigin).toBe(false)
    expect(proxy.headers).toBeUndefined()
  })

  it('serves the personal entry rather than admin HTML on user development routes', async () => {
    const config = createConfig({ command: 'serve', mode: 'user' })
    const vite = await createViteServer({
      ...config,
      configFile: false,
      server: { ...config.server, middlewareMode: true, hmr: false },
    })
    const http = createHttpServer(vite.middlewares)
    try {
      await new Promise<void>((resolve) => http.listen(0, '127.0.0.1', resolve))
      const address = http.address()
      if (!address || typeof address === 'string') throw new Error('missing fixture address')
      for (const path of ['/', '/sign-in', '/mail']) {
        const response = await fetch(`http://127.0.0.1:${address.port}${path}`)
        expect(response.status).toBe(200)
        const html = await response.text()
        expect(html).toContain('/src/user/main.tsx')
        expect(html).not.toContain('src="/src/main.tsx"')
      }
    } finally {
      http.closeAllConnections()
      await new Promise<void>((resolve, reject) =>
        http.close((error) => (error ? reject(error) : resolve())),
      )
      await vite.close()
    }
  })
})
