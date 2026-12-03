import { defineConfig } from '@playwright/test'
import { join } from 'node:path'

/**
 * Browser acceptance configuration for the independent admin and personal listeners.
 *
 * Test fixtures resolve each isolated listener's origin only during execution; desktop and
 * a constrained viewport run the same specs. The servers are started by the fixture runner
 * (`deploy/native-check.mjs`), so Playwright never builds or boots the application itself.
 * The browser runner joins that network and imports its CA into a private NSS store.
 */
export default defineConfig({
  testDir: './tests',
  testMatch: '**/*.spec.ts',
  globalSetup: './tests/native-setup.ts',
  fullyParallel: false,
  forbidOnly: Boolean(process.env.CI),
  retries: 0,
  workers: 1,
  timeout: 90_000,
  expect: { timeout: 15_000 },
  // Playwright deletes outputDir before execution; never give it the persistent mount root.
  outputDir: join(
    process.env.STARMIN_NATIVE_EVIDENCE_DIR ?? '/data/artifacts/starmin-native-browser-20261002',
    'results',
  ),
  reporter: 'list',
  use: {
    browserName: 'chromium',
    locale: 'en-US',
    timezoneId: 'UTC',
    trace: 'off',
    screenshot: 'off',
    video: 'off',
  },
  projects: [
    { name: 'desktop', use: { viewport: { width: 1440, height: 1000 } } },
    {
      name: 'mobile',
      use: { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true },
    },
  ],
})
