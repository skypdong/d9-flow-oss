import { defineConfig } from '@playwright/test'
import base from './playwright.config'

process.env.D9_TEST_WINDOWS_REPOSITORIES = 'true'

export default defineConfig({
  ...base,
  testMatch: 'windows-repositories.spec.ts',
  timeout: 120_000,
  expect: { timeout: 15_000 },
  webServer: Array.isArray(base.webServer) ? base.webServer.map(server => ({
    ...server,
    env: {
      ...server.env,
      D9_REPOSITORIES_ROOT: '',
      D9_WORKFLOW_SIMULATION_ENABLED: 'false',
      D9_WORKER_BROKER_KEY_FILE: '',
    },
  })) : base.webServer,
})
