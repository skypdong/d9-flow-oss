import { defineConfig } from '@playwright/test'
import { fileURLToPath } from 'node:url'
import { resolve, dirname } from 'node:path'
import { existsSync, mkdirSync } from 'node:fs'

const projectRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const excelFixtureNames = [
  'workbook-chart-sample.xlsx', 'workbook-chart-more.xlsx', 'report-template.xlsx',
  'report-template-missing-dashboard.xlsx', 'report-period-two.xlsx',
]
const missingExcelFixtures = excelFixtureNames.some(name => !existsSync(resolve(projectRoot, 'frontend/e2e/fixtures', name)))
const cargo = process.env.CARGO_EXECUTABLE || (process.platform === 'win32'
  ? resolve(process.env.USERPROFILE || '', '.cargo/bin/cargo.exe') : 'cargo')
const apiPort = '5091'
const frontendPort = '5175'
const repositoryFixture = resolve(projectRoot, 'verification/e2e-repositories')
mkdirSync(resolve(repositoryFixture, 'fixture-project-a'), { recursive: true })
mkdirSync(resolve(repositoryFixture, 'fixture-project-b'), { recursive: true })
const environment = {
  D9_SIMULATION_ENABLED: 'false',
  D9_ANALYSIS_ENABLED: 'false',
  D9_REPOSITORIES_ROOT: repositoryFixture,
  D9_API_PORT: apiPort,
  D9_FRONTEND_PORT: frontendPort,
  D9_DATA_DIR: resolve(projectRoot, 'verification/e2e-data'),
}

/**
 * Runs real servers against an independent catalog, without borrowing the dev app.
 */
export default defineConfig({
  testDir: './e2e',
  testIgnore: missingExcelFixtures ? '**/excel-chart.spec.ts' : [],
  timeout: 60_000,
  workers: 1,
  retries: 0,
  use: {
    baseURL: 'http://127.0.0.1:' + frontendPort,
    channel: process.env.PLAYWRIGHT_CHANNEL || (process.platform === 'win32' ? 'msedge' : undefined),
    viewport: { width: 1600, height: 1000 },
    screenshot: 'only-on-failure',
    trace: 'retain-on-failure',
  },
  webServer: [
    { command: '"' + cargo + '" run --manifest-path backend/Cargo.toml --locked', cwd: projectRoot,
      url: 'http://127.0.0.1:' + apiPort + '/api/health', env: environment, timeout: 120_000, reuseExistingServer: false },
    { command: 'npm run dev', url: 'http://127.0.0.1:' + frontendPort,
      env: environment, timeout: 60_000, reuseExistingServer: false },
  ],
})
