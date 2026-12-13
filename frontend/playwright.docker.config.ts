import { defineConfig } from '@playwright/test'
import nativeConfig from './playwright.config'

const dockerBaseUrl = process.env.D9_DOCKER_TEST_URL || 'http://127.0.0.1:5180'

/**
 * Runs the existing interaction suite against the built Docker application.
 */
export default defineConfig({
  ...nativeConfig,
  webServer: [],
  use: { ...nativeConfig.use, baseURL: dockerBaseUrl },
})
