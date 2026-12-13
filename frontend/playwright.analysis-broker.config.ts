import { defineConfig } from '@playwright/test'
import nativeConfig from './playwright.config'

/**
 * Runs only the explicitly isolated v2 fixture app; no native server or real worker is started.
 */
export default defineConfig({
  ...nativeConfig,
  testMatch: 'analysis-broker.spec.ts',
  workers: 1,
  retries: 0,
  webServer: [],
  use: { ...nativeConfig.use, baseURL: 'http://127.0.0.1:5196' },
})
