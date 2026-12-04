/// <reference types="vitest/config" />
import { fileURLToPath } from 'node:url'

import tailwindcss from '@tailwindcss/vite'
import { tanstackRouter } from '@tanstack/router-plugin/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

export default defineConfig(({ mode }) => ({
  base: mode === 'user' ? '/' : './',
  appType: mode === 'user' ? 'mpa' : 'spa',
  plugins: [
    ...(mode === 'user' ? [] : [tanstackRouter({ target: 'react', autoCodeSplitting: true })]),
    react(),
    tailwindcss(),
    {
      name: 'personal-development-entry',
      configureServer(server) {
        if (mode !== 'user') return
        server.middlewares.use((request, _response, next) => {
          if (request.method === 'GET' && request.url) {
            const url = new URL(request.url, 'http://localhost')
            if (
              [
                '/',
                '/index.html',
                '/sign-in',
                '/mail',
                '/contacts',
                '/calendar',
                '/rules',
                '/preferences',
              ].includes(url.pathname)
            ) {
              request.url = `/user.html${url.search}`
            }
          }
          next()
        })
      },
    },
  ],
  build: {
    outDir: mode === 'user' ? 'dist/user' : 'dist/admin',
    rollupOptions: { input: mode === 'user' ? 'user.html' : 'index.html' },
  },
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url)),
    },
  },
  server: {
    host: 'localhost',
    port: mode === 'user' ? 5174 : 5173,
    strictPort: true,
    proxy: {
      '/api/v1': {
        target:
          process.env.STARMIN_API ??
          (mode === 'user' ? 'http://localhost:8081' : 'http://localhost:8080'),
        // Backend public_origin must be this Vite surface's origin; retain both browser headers.
        changeOrigin: false,
      },
    },
  },
  test: {
    environment: 'node',
    // Bound jsdom/coverage workers even when a container sees the host's CPU count.
    maxWorkers: 2,
    setupFiles: ['./src/test-setup.ts'],
    include: ['src/**/*.test.{ts,tsx}', 'tests/**/*.test.ts'],
    coverage: {
      provider: 'v8',
      include: ['src/api/**', 'src/i18n/**'],
    },
  },
}))
